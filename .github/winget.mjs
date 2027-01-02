// Opens the winget-pkgs pull request for a stable release: the newest manifest winget has of Arke
// with this release's version, date, download links, hashes and notes link. Nothing else changes, so
// what the reviewers there asked for stays. Run by .github/workflows/winget.yml after a release.
//
//   TAG=v0.15.2 GITHUB_REPOSITORY=owner/name GH_TOKEN=… node .github/winget.mjs
//
// Without SUBMIT=true it only shows the files, and writes `send` to $GITHUB_OUTPUT: whether there
// is anything to send. With it, GH_TOKEN is the maintainer's token: the branch goes into their fork
// of winget-pkgs, through the API, so nothing is downloaded and run.

import { appendFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { github } from './close-stale.mjs';

const UPSTREAM = 'microsoft/winget-pkgs';
const OWNER = 'Koimsurai';
const FORK = `${OWNER}/winget-pkgs`;
const PACKAGE = 'Koimsurai.Arke';
const FOLDER = 'manifests/k/Koimsurai/Arke';
const AUTHOR = { name: OWNER, email: '132542914+Koimsurai@users.noreply.github.com' };

/** `1.2.3` as numbers, or null: winget gets stable releases only. */
export function triple(version) {
  const match = /^(\d+)\.(\d+)\.(\d+)$/.exec(version);
  return match && match.slice(1).map(Number);
}

const compare = (a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2];

/** The manifest to start from: the newest one before `version`, merged or still in our own open pull
 * request (`{ version, repo, ref }`). */
export function newestBefore(version, manifests) {
  const target = triple(version);
  return manifests
    .filter((m) => triple(m.version) && compare(triple(m.version), target) < 0)
    .reduce((best, m) => (!best || compare(triple(m.version), triple(best.version)) > 0 ? m : best), null);
}

/** What the manifest needs to know of a release (GitHub's JSON). */
export function facts(release, repo) {
  const version = release.tag_name.slice(1);
  const installers = {};
  for (const [arch, name] of [
    ['x64', `arke-${version}-setup.exe`],
    ['arm64', `arke-${version}-arm64-setup.exe`],
  ]) {
    const asset = release.assets.find((a) => a.name === name && a.state === 'uploaded');
    const hash = /^sha256:([0-9a-f]{64})$/.exec(asset?.digest ?? '')?.[1];
    if (!hash) throw new Error(`the release has no ${name} with a SHA-256`);
    installers[arch] = {
      InstallerUrl: `https://github.com/${repo}/releases/download/v${version}/${name}`,
      InstallerSha256: hash.toUpperCase(),
    };
  }
  return {
    version,
    installers,
    PackageVersion: version,
    ReleaseDate: release.published_at.slice(0, 10),
    ReleaseNotesUrl: `https://github.com/${repo}/releases/tag/v${version}`,
  };
}

/** `files` (`{ name, text }`) of version `from` for the release `facts` tells of. Each installer
 * entry takes the values of the architecture it is for. */
export function updated(files, from, facts) {
  const seen = new Set();
  const changed = files.map(({ name, text }) => {
    let arch = null;
    const lines = text.split('\n').map((line) => {
      const [, start, key, value, end] = /^(\s*(?:- )?)(\w+): (.*?)(\r?)$/.exec(line) ?? [];
      if (key === 'Architecture') arch = value;
      let next;
      if (key === 'InstallerUrl' || key === 'InstallerSha256') {
        next = facts.installers[arch]?.[key];
        if (!next) throw new Error(`${name} has an installer for ${arch}, which the release hasn't`);
        seen.add(`${key} ${arch}`);
      } else if (['PackageVersion', 'ReleaseDate', 'ReleaseNotesUrl'].includes(key)) {
        next = facts[key];
        seen.add(key);
      }
      return next ? `${start}${key}: ${next}${end}` : line;
    });
    return { name, text: lines.join('\n') };
  });
  const wanted = ['PackageVersion', 'ReleaseDate', 'ReleaseNotesUrl'];
  for (const arch of Object.keys(facts.installers)) wanted.push(`InstallerUrl ${arch}`, `InstallerSha256 ${arch}`);
  const missing = wanted.filter((key) => !seen.has(key));
  if (missing.length) throw new Error(`the ${from} manifest has no ${missing.join(', ')}`);
  // A field that came to hold the version since would be sent with the old one.
  for (const { name, text } of changed) {
    const line = text.split('\n').find((l) => l.includes(from));
    if (line) throw new Error(`${name} still says ${from}: ${line.trim()}`);
  }
  return changed;
}

/** The pull request's text, after winget-pkgs' template. Only what was done is checked. */
export function describe(facts, from) {
  return `## 📖 Description

Update: ${PACKAGE} to ${facts.version}. Only the version, release date, installer URLs, hashes and release notes link change from ${from}.

Release notes: ${facts.ReleaseNotesUrl}

Sent by Arke's release workflow.

## ✅ Checklist

- [x] Signed the [Contributor License Agreement](https://cla.opensource.microsoft.com)
- [ ] Linked to an issue (if applicable)

## 📦 Manifest Checklist

- [x] Checked that there aren't other open [pull requests](https://github.com/microsoft/winget-pkgs/pulls) for the same manifest update/change
- [x] This PR only modifies one (1) manifest
- [ ] Validated manifest locally with \`winget validate --manifest <path>\` ([validation guide](https://github.com/microsoft/winget-pkgs/blob/master/doc/ValidationFailureGuide.md))
- [ ] Tested manifest locally with \`winget install --manifest <path>\`
- [ ] Manifest conforms to the [1.28 schema](https://github.com/microsoft/winget-pkgs/tree/master/doc/manifest/schema/1.28.0)
`;
}

const get = async (path) => (await github('GET', path)).data;

/** What winget has of Arke, and what is on its way: the merged versions, and those of open pull
 * requests, whoever's (`{ version, repo, ref, pull, ours }`). */
async function known() {
  const merged = (await get(`/repos/${UPSTREAM}/contents/${FOLDER}`))
    .filter((entry) => entry.type === 'dir' && triple(entry.name))
    .map((entry) => ({ version: entry.name, repo: UPSTREAM, ref: 'master' }));
  const query = encodeURIComponent(`repo:${UPSTREAM} is:pr is:open in:title ${PACKAGE}`);
  const open = [];
  for (const { number } of (await get(`/search/issues?per_page=100&q=${query}`)).items) {
    const files = await get(`/repos/${UPSTREAM}/pulls/${number}/files?per_page=100`);
    const versions = files
      .filter((file) => file.filename.startsWith(`${FOLDER}/`) && file.status !== 'removed')
      .map((file) => file.filename.slice(FOLDER.length + 1).split('/')[0]);
    const { head } = await get(`/repos/${UPSTREAM}/pulls/${number}`);
    for (const version of new Set(versions)) {
      open.push({ version, repo: head.repo?.full_name, ref: head.sha, pull: number, ours: head.repo?.full_name === FORK });
    }
  }
  return { merged, open };
}

/** Why `version` needs no pull request, or null. `again`: asked for by hand, so one that was closed
 * unmerged doesn't stop it. */
async function sentAlready(version, { merged, open }, again) {
  if (merged.some((m) => m.version === version)) return { why: `winget has ${version} already` };
  const link = (number) => `https://github.com/${UPSTREAM}/pull/${number}`;
  const other = open.find((m) => m.version === version);
  if (other) return { why: `${version} is waiting there: ${link(other.pull)}`, look: !other.ours };
  // The search takes a while to know a new pull request; this list doesn't.
  const own = await get(`/repos/${UPSTREAM}/pulls?state=all&head=${OWNER}:${PACKAGE}-${version}`);
  const kept = own.find((pull) => pull.state === 'open' || pull.merged_at);
  if (kept) return { why: `${version} was sent: ${link(kept.number)}` };
  if (own.length && !again) return { why: `the pull request for ${version} was closed: ${link(own[0].number)}`, look: true };
  return null;
}

/** Whether the token can do what is asked of it, before anything is sent. */
async function checkToken() {
  const make =
    'make a classic token of your own with only public_repo and put it in the secret WINGET_TOKEN of the environment "winget"';
  if (!process.env.GH_TOKEN) throw new Error(`there is no token: ${make}`);
  const response = await fetch('https://api.github.com/user', {
    headers: { authorization: `bearer ${process.env.GH_TOKEN}`, accept: 'application/vnd.github+json' },
  });
  if (response.status === 401) throw new Error(`the token has expired or was revoked: ${make}`);
  if (!response.ok) throw new Error(`checking the token: GitHub answered ${response.status}`);
  const { login } = await response.json();
  if (login !== OWNER) throw new Error(`the token is ${login}'s, not ${OWNER}'s: ${make}`);
  const scopes = (response.headers.get('x-oauth-scopes') ?? '').split(',').map((s) => s.trim());
  if (!scopes.includes('public_repo') && !scopes.includes('repo')) {
    throw new Error(`the token has no public_repo scope: ${make}`);
  }
  const expires = response.headers.get('github-authentication-token-expiration');
  if (expires) console.log(`::notice title=winget token::The token works until ${expires}.`);
}

/** The branch with the manifest in the fork, on its own master (bringing that up to date takes the
 * `workflow` scope), and the pull request. A branch left by a try that stopped there is replaced. */
async function submit(facts, from, files) {
  const title = `Update: ${PACKAGE} to ${facts.version}`;
  const branch = `${PACKAGE}-${facts.version}`;
  const parent = (await get(`/repos/${FORK}/git/ref/heads/master`)).object.sha;
  const base = (await get(`/repos/${FORK}/git/commits/${parent}`)).tree.sha;
  const post = async (path, body) => (await github('POST', path, body)).data;
  const tree = await post(`/repos/${FORK}/git/trees`, {
    base_tree: base,
    tree: files.map(({ name, text }) => ({
      path: `${FOLDER}/${facts.version}/${name}`,
      mode: '100644',
      type: 'blob',
      content: text,
    })),
  });
  const commit = await post(`/repos/${FORK}/git/commits`, {
    message: title,
    tree: tree.sha,
    parents: [parent],
    author: AUTHOR,
    committer: AUTHOR,
  });
  const left = await get(`/repos/${FORK}/git/matching-refs/heads/${branch}`);
  if (left.some((ref) => ref.ref === `refs/heads/${branch}`)) {
    await github('PATCH', `/repos/${FORK}/git/refs/heads/${branch}`, { sha: commit.sha, force: true });
  } else {
    await post(`/repos/${FORK}/git/refs`, { ref: `refs/heads/${branch}`, sha: commit.sha });
  }
  const pull = await post(`/repos/${UPSTREAM}/pulls`, {
    title,
    head: `${OWNER}:${branch}`,
    base: 'master',
    body: describe(facts, from),
  });
  return pull.html_url;
}

/** A line in the log and on the run's page. */
function say(text, command = '') {
  console.log(`${command}${text}`);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${text}\n\n`);
}

export async function main() {
  const repo = process.env.GITHUB_REPOSITORY;
  const tag = process.env.TAG;
  const sending = process.env.SUBMIT === 'true';
  const again = process.env.GITHUB_EVENT_NAME === 'workflow_dispatch';
  const result = (send) => {
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `send=${send}\n`);
    return send;
  };
  if (!tag?.startsWith('v') || !triple(tag.slice(1))) {
    say(`${tag} isn't a stable release: nothing for winget.`);
    return result(false);
  }
  if (sending) {
    await checkToken();
    say('The token works.');
  }
  const release = await get(`/repos/${repo}/releases/tags/${tag}`).catch((err) => {
    // Not out: the release run failed and says so itself.
    if (!again && /answered 404/.test(err.message)) return null;
    throw err;
  });
  if (!release || release.draft || release.prerelease) {
    say(`${tag} isn't out as a stable release: nothing for winget.`);
    return result(false);
  }
  const about = facts(release, repo);
  const manifests = await known();
  const sent = await sentAlready(about.version, manifests, again);
  if (sent) say(`Nothing to send: ${sent.why}`, sent.look ? '::warning title=winget::' : '');
  if (sent && sending) return result(false);

  const from = newestBefore(about.version, [...manifests.merged, ...manifests.open.filter((m) => m.ours)]);
  if (!from && sent) return result(false);
  if (!from) throw new Error(`winget has no manifest from before ${about.version} to start from`);
  const folder = `${FOLDER}/${from.version}`;
  const files = [];
  for (const { path, name } of await get(`/repos/${from.repo}/contents/${folder}?ref=${from.ref}`)) {
    const { content } = await get(`/repos/${from.repo}/contents/${path}?ref=${from.ref}`);
    files.push({ name, text: Buffer.from(content, 'base64').toString('utf8') });
  }
  const manifest = updated(files, from.version, about);
  if (sending) {
    say(`Sent ${about.version} to winget: ${await submit(about, from.version, manifest)}`);
    return result(true);
  }
  const place = from.pull ? `our open pull request ${from.pull}` : 'winget-pkgs';
  say(`The manifest of ${about.version}, from the ${from.version} one in ${place}:`);
  for (const { name, text } of manifest) say(`${name}\n\n\`\`\`yaml\n${text}\`\`\``);
  return result(!sent);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  try {
    await main();
  } catch (err) {
    const text = `${process.env.TAG} was not sent to winget: ${err.message}. The release itself is not affected. Once that is put right, run the workflow "winget" by hand for this tag, with "Only show what would be sent" off.`;
    say(text.replaceAll('\n', ' '), '::error title=Not sent to winget::');
    process.exitCode = 1;
  }
}
