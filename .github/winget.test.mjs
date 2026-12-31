// node --test .github/winget.test.mjs
import assert from 'node:assert/strict';
import test from 'node:test';
import { facts, main, newestBefore, triple, updated } from './winget.mjs';

const REPO = 'Koimsurai/Arke';
const UPSTREAM = '/repos/microsoft/winget-pkgs';
const FORK = '/repos/Koimsurai/winget-pkgs';
const FOLDER = 'manifests/k/Koimsurai/Arke';
const HASH = { x64: 'ab'.repeat(32), arm64: 'cd'.repeat(32) };

const release = (version, more = {}) => ({
  tag_name: `v${version}`,
  draft: false,
  prerelease: false,
  published_at: '2027-01-05T23:59:59Z',
  assets: [
    { name: `arke-${version}-setup.exe`, state: 'uploaded', digest: `sha256:${HASH.x64}` },
    { name: `arke-${version}-arm64-setup.exe`, state: 'uploaded', digest: `sha256:${HASH.arm64}` },
  ],
  ...more,
});

const link = (version, arm = '') =>
  `https://github.com/${REPO}/releases/download/v${version}/arke-${version}${arm}-setup.exe`;
const installer = (version, date, x64, arm64) => `PackageIdentifier: Koimsurai.Arke
PackageVersion: ${version}
ReleaseDate: ${date}
Installers:
- Architecture: x64
  Scope: user
  InstallerUrl: ${link(version)}
  InstallerSha256: ${x64}
- Architecture: x64
  Scope: machine
  InstallerUrl: ${link(version)}
  InstallerSha256: ${x64}
- Architecture: arm64
  Scope: user
  InstallerUrl: ${link(version, '-arm64')}
  InstallerSha256: ${arm64}
ManifestVersion: 1.28.0
`;
const locale = (version) => `PackageVersion: ${version}
Description: |-
  檔案總管: 不會卡住
ReleaseNotesUrl: https://github.com/${REPO}/releases/tag/v${version}
`;
const manifest = (version) => [
  { name: 'Koimsurai.Arke.installer.yaml', text: installer(version, '2026-12-09', 'AA', 'BB') },
  { name: 'Koimsurai.Arke.locale.en-US.yaml', text: locale(version) },
];
const next = (version) => [
  {
    name: 'Koimsurai.Arke.installer.yaml',
    text: installer(version, '2027-01-05', HASH.x64.toUpperCase(), HASH.arm64.toUpperCase()),
  },
  { name: 'Koimsurai.Arke.locale.en-US.yaml', text: locale(version) },
];

test('each installer gets the values of its architecture, and nothing else changes', () => {
  assert.deepEqual(updated(manifest('0.15.2'), '0.15.2', facts(release('0.15.3'), REPO)), next('0.15.3'));
});

test('lines that end in CR LF still do', () => {
  const crlf = (files) => files.map(({ name, text }) => ({ name, text: text.replaceAll('\n', '\r\n') }));
  assert.deepEqual(updated(crlf(manifest('0.15.2')), '0.15.2', facts(release('0.15.3'), REPO)), crlf(next('0.15.3')));
});

test('a manifest this does not understand is not sent', () => {
  const about = facts(release('0.15.3'), REPO);
  const change = (from, to) => manifest('0.15.2').map((f) => ({ ...f, text: f.text.replaceAll(from, to) }));
  assert.throws(() => updated(change('arm64\n', 'x86\n'), '0.15.2', about), /installer for x86/);
  assert.throws(() => updated(change('ReleaseDate', 'Released'), '0.15.2', about), /no ReleaseDate/);
  assert.throws(
    () => updated(change('ManifestVersion', 'DisplayVersion: 0.15.2\nManifestVersion'), '0.15.2', about),
    /still says 0\.15\.2: DisplayVersion/,
  );
});

test('a release without an installer or its hash is not sent', () => {
  const files = release('0.15.3');
  files.assets[1].digest = null;
  assert.throws(() => facts(files, REPO), /no arke-0\.15\.3-arm64-setup\.exe/);
});

test('the newest manifest before the version, by number', () => {
  const of = (...versions) => versions.map((version) => ({ version }));
  assert.equal(newestBefore('0.16.0', of('0.9.9', '0.15.10', '0.15.9', '0.16.0', '0.17.0', 'x')).version, '0.15.10');
  assert.equal(newestBefore('0.9.0', of('0.9.0')), null);
  assert.equal(triple('0.16.0-rc.1'), null);
});

/** GitHub with these versions merged and these pull requests (`{ number, version, from, state }`):
 * runs `main`, and gives what it returned, wrote and printed. */
async function run(version, { merged = ['0.12.2'], pulls = [], found = pulls, branch = false, env = {}, ...more }) {
  const wrote = [];
  const lines = [];
  const answer = (status, data, headers = {}) =>
    new Response(JSON.stringify(data), { status, headers: { 'content-type': 'application/json', ...headers } });
  const dir = (repo, v) => manifest(v).map(({ name }) => ({ name, path: `${FOLDER}/${v}/${name}`, type: 'file' }));
  const real = { fetch: globalThis.fetch, log: console.log, env: { ...process.env } };
  globalThis.fetch = async (url, { method = 'GET', body } = {}) => {
    const { pathname, searchParams } = new URL(url);
    if (method !== 'GET') {
      wrote.push({ call: `${method} ${pathname}`, body: JSON.parse(body) });
      return answer(201, { sha: `new-${wrote.length}`, html_url: 'https://pull' });
    }
    if (pathname === '/user') {
      return more.token === 'expired'
        ? answer(401, {})
        : answer(200, { login: more.login ?? 'Koimsurai' }, { 'x-oauth-scopes': more.scopes ?? 'public_repo' });
    }
    if (pathname === `/repos/${REPO}/releases/tags/v${version}`) {
      return more.release === null ? answer(404, {}) : answer(200, release(version, more.release));
    }
    if (pathname === '/search/issues') {
      return answer(200, { items: found.filter((p) => p.state === 'open').map(({ number }) => ({ number })) });
    }
    if (pathname === `${UPSTREAM}/contents/${FOLDER}`) {
      return answer(200, merged.map((name) => ({ name, type: 'dir' })));
    }
    if (pathname === `${UPSTREAM}/pulls`) {
      const head = searchParams.get('head');
      const own = pulls.filter((p) => p.from !== 'other' && `Koimsurai:Koimsurai.Arke-${p.version}` === head);
      return answer(200, own.map(({ number, state }) => ({ number, state, merged_at: null })));
    }
    const pull = pulls.find((p) => pathname.startsWith(`${UPSTREAM}/pulls/${p.number}`));
    if (pull && pathname.endsWith('/files')) {
      return answer(200, dir('', pull.version).map(({ path }) => ({ filename: path, status: 'added' })));
    }
    if (pull) {
      const owner = pull.from ?? 'Koimsurai';
      return answer(200, { head: { sha: `head-${pull.number}`, repo: { full_name: `${owner}/winget-pkgs` } } });
    }
    const at = /^(\/repos\/[^/]+\/winget-pkgs)\/contents\/manifests\/k\/Koimsurai\/Arke\/([^/]+)(?:\/(.+))?$/.exec(pathname);
    if (at) {
      const [, repo, v, name] = at;
      const ours = pulls.some((p) => p.version === v && repo === FORK && searchParams.get('ref') === `head-${p.number}`);
      const there = ours || (repo === UPSTREAM && merged.includes(v) && searchParams.get('ref') === 'master');
      if (!there) return answer(404, {});
      if (!name) return answer(200, dir(repo, v));
      const { text } = manifest(v).find((f) => f.name === name);
      return answer(200, { content: Buffer.from(text).toString('base64') });
    }
    if (pathname === `${FORK}/git/ref/heads/master`) return answer(200, { object: { sha: 'old-master' } });
    if (pathname === `${FORK}/git/commits/old-master`) return answer(200, { tree: { sha: 'old-tree' } });
    if (pathname.startsWith(`${FORK}/git/matching-refs/heads/`)) {
      const ref = `refs/heads/${pathname.split('/heads/')[1]}`;
      return answer(200, branch ? [{ ref }] : [{ ref: `${ref}0` }]);
    }
    return answer(404, { url });
  };
  console.log = (line) => lines.push(line);
  for (const key of ['GITHUB_OUTPUT', 'GITHUB_STEP_SUMMARY', 'GITHUB_EVENT_NAME', 'SUBMIT']) delete process.env[key];
  Object.assign(process.env, { GH_TOKEN: 'test', GITHUB_REPOSITORY: REPO, TAG: `v${version}`, ...env });
  try {
    return { sent: await main(), wrote, log: lines.join('\n') };
  } finally {
    globalThis.fetch = real.fetch;
    console.log = real.log;
    process.env = real.env;
  }
}

const SUBMIT = { env: { SUBMIT: 'true' } };
const BY_HAND = { env: { SUBMIT: 'true', GITHUB_EVENT_NAME: 'workflow_dispatch' } };

test('the pull request: one commit on the fork as it is, with only the new files', async () => {
  const { sent, wrote } = await run('0.15.3', SUBMIT);
  assert.equal(sent, true);
  assert.deepEqual(
    wrote.map((w) => w.call),
    [`POST ${FORK}/git/trees`, `POST ${FORK}/git/commits`, `POST ${FORK}/git/refs`, `POST ${UPSTREAM}/pulls`],
  );
  const [tree, commit, ref, pull] = wrote.map((w) => w.body);
  assert.equal(tree.base_tree, 'old-tree');
  assert.deepEqual(
    tree.tree.map(({ path, content }) => ({ name: path, text: content })),
    next('0.15.3').map(({ name, text }) => ({ name: `${FOLDER}/0.15.3/${name}`, text })),
  );
  assert.deepEqual(commit.parents, ['old-master']);
  assert.equal(commit.author.email, '132542914+Koimsurai@users.noreply.github.com');
  assert.deepEqual(ref, { ref: 'refs/heads/Koimsurai.Arke-0.15.3', sha: 'new-2' });
  assert.equal(pull.title, 'Update: Koimsurai.Arke to 0.15.3');
  assert.equal(pull.head, 'Koimsurai:Koimsurai.Arke-0.15.3');
  assert.match(pull.body, /change from 0\.12\.2\./);
  assert.match(pull.body, /- \[ \] Tested manifest locally/);
});

test('without SUBMIT it only shows the files', async () => {
  const { sent, wrote, log } = await run('0.15.3', {});
  assert.equal(sent, true);
  assert.deepEqual(wrote, []);
  assert.match(log, /from the 0\.12\.2 one in winget-pkgs/);
});

test('our open pull request of the version before is what the next one starts from', async () => {
  const pulls = [{ number: 7, version: '0.15.2', state: 'open' }];
  const { log, sent } = await run('0.15.3', { pulls });
  assert.equal(sent, true);
  assert.match(log, /from the 0\.15\.2 one in our open pull request 7/);
});

test('nobody else’s pull request is', async () => {
  const pulls = [{ number: 7, version: '0.15.2', state: 'open', from: 'other' }];
  assert.match((await run('0.15.3', { pulls })).log, /from the 0\.12\.2 one in winget-pkgs/);
});

test('a version that is there, or on its way, is not sent again', async () => {
  const open = [{ number: 7, version: '0.15.3', state: 'open' }];
  for (const known of [
    { merged: ['0.12.2', '0.15.3'] },
    { pulls: open },
    // Too new for the search.
    { pulls: open, found: [] },
    { pulls: [{ ...open[0], from: 'other' }] },
  ]) {
    const { sent, wrote } = await run('0.15.3', { ...known, ...SUBMIT });
    assert.equal(sent, false);
    assert.deepEqual(wrote, []);
  }
});

test('one that was closed there is sent again only by hand', async () => {
  const pulls = [{ number: 7, version: '0.15.3', state: 'closed' }];
  const { sent, log } = await run('0.15.3', { pulls, ...SUBMIT });
  assert.equal(sent, false);
  assert.match(log, /::warning .*was closed/);
  const again = await run('0.15.3', { pulls, branch: true, ...BY_HAND });
  assert.equal(again.sent, true);
  assert.equal(again.wrote[2].call, `PATCH ${FORK}/git/refs/heads/Koimsurai.Arke-0.15.3`);
});

test('previews and releases that are not out are left alone', async () => {
  assert.equal((await run('0.16.0-rc.1', SUBMIT)).sent, false);
  assert.equal((await run('0.15.3', { release: null })).sent, false);
  assert.equal((await run('0.15.3', { release: { prerelease: true } })).sent, false);
  await assert.rejects(run('0.15.3', { release: null, env: { GITHUB_EVENT_NAME: 'workflow_dispatch' } }), /404/);
});

test('a token that cannot do it is named before anything is written', async () => {
  const refused = (more, why) => assert.rejects(run('0.15.3', { ...more, env: { SUBMIT: 'true', ...more.env } }), why);
  await refused({ env: { GH_TOKEN: '' } }, /there is no token/);
  await refused({ token: 'expired' }, /expired/);
  await refused({ scopes: 'gist' }, /no public_repo/);
  await refused({ login: 'someone' }, /someone's, not Koimsurai's/);
});
