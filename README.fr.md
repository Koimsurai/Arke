<p align="center"><img src="crates/app/assets/brand/arke.svg" width="96" alt="Logo d'Arke"></p>

<h1 align="center">Arke</h1>

<p align="center"><b>Un explorateur de fichiers pour Windows qui ne se fige jamais.</b><br>
Rendu par GPU, écrit en Rust, un seul petit exe.</p>

<p align="center">
  <a href="https://github.com/Koimsurai/Arke/releases"><img src="https://img.shields.io/github/v/release/Koimsurai/Arke?label=download" alt="Dernière version"></a>
  <a href="https://github.com/Koimsurai/Arke/actions/workflows/ci.yml"><img src="https://github.com/Koimsurai/Arke/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4" alt="Windows 10 et 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-blue" alt="AGPL-3.0"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <b>Français</b> · <a href="README.ko.md">한국어</a></p>

<p><b>Télécharger</b> pour Windows 10 et 11 · <a href="https://github.com/Koimsurai/Arke/releases">Toutes les versions</a></p>

| | x64 | ARM64 |
| --- | --- | --- |
| **Installateur** | [arke-setup.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke-setup.exe) | [arke-arm64-setup.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke-arm64-setup.exe) |
| **Portable** | [arke.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke.exe) | [arke-arm64.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke-arm64.exe) |

- **Toujours réactif.** Liste, tri, miniatures, recherche et opérations sur les fichiers ne bloquent jamais la fenêtre.
- **Trouve tout instantanément.** Un index des noms de fichiers de vos lecteurs, à jour dès l'ouverture.
- **Les grosses opérations sont rapides.** 20 000 fichiers vers la Corbeille en 0,2 s, avec progression, pause et annulation.

<p align="center"><img src=".github/assets/preview.png" alt="Arke affichant un dossier avec le volet d'aperçu ouvert"></p>

## Pourquoi Arke

**Il reste réactif.** L'affichage des listes, le tri, les miniatures, les tailles de dossiers, la recherche
et les opérations sur les fichiers s'exécutent tous hors du thread de l'interface. Un partage réseau
inaccessible ou un dossier de 100 000 fichiers ne vous empêche ni de faire défiler, ni de saisir du texte, ni de changer d'onglet.

**Il trouve tout, instantanément.** Arke tient à jour un index des noms de fichiers de vos lecteurs locaux. Avec le
service optionnel en arrière-plan, il lit directement la table de fichiers maîtresse (MFT) de NTFS, indexe des millions de
fichiers en quelques secondes et suit le journal des modifications, de sorte que l'index est à jour dès que vous l'ouvrez.

**Les opérations sur les fichiers ne vous font pas attendre.** Un dossier de 20 000 fichiers part dans la Corbeille en
0,2 s au lieu de 47 s dans l'Explorateur de fichiers, et se restaure comme d'habitude. Les copies et les déplacements affichent leur progression,
se mettent en file d'attente sur un même lecteur, peuvent être suspendus et peuvent être annulés.

**Il est conçu pour travailler dans de nombreux dossiers à la fois.** Les onglets vivent dans une barre latérale verticale, peuvent être
épinglés et enregistrés comme espaces de travail nommés. Tout onglet se divise en deux volets qui naviguent de façon synchronisée ou comparent
leur contenu, et faire glisser un fichier sur un onglet, un favori ou un segment du chemin le dépose
directement là.

**Il respecte votre système.** Arke n'a aucune télémétrie. En dehors du service de recherche optionnel, que
Windows enregistre à l'installation, Arke n'écrit dans le registre que si vous activez
« Ouvrir les dossiers dans Arke » : il s'enregistre alors comme gestionnaire de dossiers de votre compte Windows
(uniquement sous `HKEY_CURRENT_USER\Software\Classes`), et désactiver l'option remet tout comme avant.
Les extensions de shell d'autres programmes s'exécutent dans un processus séparé : une extension défectueuse ne peut donc pas faire tomber Arke.

Si Arke vous est utile, une ⭐ sur GitHub aide d'autres personnes à le trouver.

Arke a été présenté dans la [lettre technique hebdomadaire n° 420 de Ruan Yifeng](https://www.ruanyifeng.com/blog/2026/11/weekly-issue-420.html) et figure dans [awesome-rust](https://github.com/rust-unofficial/awesome-rust), [awesome-gpui](https://github.com/zed-industries/awesome-gpui) et sur AlternativeTo.

<p><a href="https://alternativeto.net/software/arke/about/?utm_source=badge&utm_medium=referral"><img src="https://alternativeto.net/static/badges/badge-compact-color.svg" alt="Arke sur AlternativeTo" height="40"></a></p>

## Fonctionnalités

<table>
  <tr>
    <td width="50%"><img src=".github/assets/split-view.png" alt="Un onglet divisé en deux volets, détails à gauche et icônes à droite"></td>
    <td width="50%"><img src=".github/assets/context-menu.png" alt="Le menu contextuel d'Arke"></td>
  </tr>
  <tr>
    <td>Divisez n'importe quel onglet en deux volets qui naviguent de façon synchronisée ou comparent leur contenu.</td>
    <td>Un menu contextuel rapide qui lui est propre, avec le menu Windows complet à un clic.</td>
  </tr>
  <tr>
    <td width="50%"><img src=".github/assets/quick-look.png" alt="L'aperçu rapide affichant un fichier Markdown"></td>
    <td width="50%"><img src=".github/assets/properties.png" alt="La fenêtre Propriétés d'Arke pour un dossier"></td>
  </tr>
  <tr>
    <td>L'aperçu rapide (Space) affiche le Markdown comme le fait GitHub, ainsi que les images, les PDF, les fichiers Office et le code.</td>
    <td>Une fenêtre Propriétés qui lui est propre (Alt+Enter) et qui montre où va l'espace d'un dossier.</td>
  </tr>
  <tr>
    <td width="50%"><img src=".github/assets/icons-light.png" alt="Affichage Icônes dans le thème clair"></td>
    <td width="50%"><img src=".github/assets/themes.png" alt="Paramètres du thème et de la couleur d'accentuation"></td>
  </tr>
  <tr>
    <td>Affichages Détails, Icônes et Colonnes, avec un volet d'aperçu pour la plupart des types de fichiers.</td>
    <td>Thèmes clair, sombre et gris foncé, couleurs d'accentuation, et une teinte ou une image d'arrière-plan.</td>
  </tr>
</table>

**Naviguer**
- Affichages Détails, Icônes (toutes tailles jusqu'à 256 px, Ctrl+molette de la souris) et Colonnes. En Détails, les dossiers
  peuvent se développer sur place, et vous pouvez trier selon plusieurs colonnes, réorganiser les colonnes et afficher les cibles des liens.
  Les éléments peuvent être groupés, et un clic sur l'en-tête d'un groupe le réduit.
- Chaque dossier mémorise son affichage et son tri.
- Des onglets que vous pouvez épingler ou enregistrer comme espaces de travail. Divisez un onglet en deux volets avec un seul aperçu partagé,
  une navigation synchronisée et la comparaison de dossiers. Clic central ou Ctrl+clic sur un dossier dans la barre latérale, sur
  Accueil ou dans la barre d'adresse pour l'ouvrir dans un nouvel onglet (Ctrl+double-clic dans la liste de fichiers) ;
  Ctrl+clic central l'ouvre et y bascule.
- La zone de recherche se trouve au milieu de la barre de titre et recherche dans le volet actif. Chaque volet a
  sa propre ligne avec Monter d'un niveau, son chemin et ses boutons d'affichage : en affichage divisé, chaque côté garde donc son propre
  filtre.
- Faites glisser un onglet hors de la fenêtre pour lui donner sa propre fenêtre, ou déposez des fichiers sur un onglet pour les copier ou les déplacer dans
  son dossier.
- Favoris en haut de la barre latérale et sur Accueil, sous forme de vignettes et de liste : ajoutez un dossier ou un onglet depuis
  son menu, ou faites-le glisser là. Faites-les glisser pour les réorganiser (les autres se poussent, comme les icônes d'applications sur un
  téléphone) ou hors de la zone pour les retirer, et renommez-les sans renommer le dossier. Les dossiers épinglés à
  l'Accès rapide dans l'Explorateur de fichiers apparaissent aussi.
- Une seule fenêtre par défaut (depuis la 0.7) : les dossiers d'autres applications, Win+E et un nouveau lancement d'Arke ajoutent un
  onglet à la fenêtre que vous avez utilisée en dernier. Désactivez « Fenêtre unique » dans les paramètres pour avoir une fenêtre chacun.
- Avec « Les nouvelles fenêtres s'ouvrent sur : Derniers onglets », les fenêtres ouvertes quand vous quittez Arke (ou que Windows s'arrête)
  reviennent avec leurs onglets. Une fenêtre que vous fermez pendant que d'autres restent ouvertes n'est pas conservée.
- Dossiers qui s'ouvrent au survol pendant un glisser-déposer, une étagère pour rassembler des fichiers de différents dossiers, et une page Accueil
  avec vos favoris, vos fichiers récents, vos lecteurs et vos emplacements réseau, chacun avec son propre menu
  du clic droit (les lecteurs ont Éjecter, Formater, Nettoyage de disque et Propriétés).
- Balayez avec deux doigts sur un pavé tactile pour revenir en arrière et avancer, comme dans un navigateur.
- La barre latérale peut être élargie en faisant glisser son bord et se réduit en une colonne d'icônes (Ctrl+B),
  qui peut être réglée pour s'ouvrir par-dessus le contenu quand le pointeur reste dessus (désactivé
  par défaut). Favoris, Ce PC et Réseau se réduisent chacun d'un clic sur leur titre, Accueil, Favoris et
  Ce PC peuvent être masqués, et l'arborescence des dossiers suit le dossier où vous êtes. Le › devant
  le lecteur dans la barre de chemin mène à Accueil, à Documents, à n'importe quel lecteur ou à un partage réseau que vous avez ouvert. Les colonnes de l'affichage Colonnes sont redimensionnables.
- Échelle de l'interface de 80 % à 150 %, en plus de l'échelle propre à Windows.
- Palette de commandes (Ctrl+Shift+P) pour toutes les commandes, et raccourcis modifiables.

**Aperçu**
- Un volet d'aperçu redimensionnable et l'aperçu rapide (Space) pour les images (SVG aussi), les PDF, Word, Excel et
  PowerPoint, le texte et le code avec coloration syntaxique, le Markdown, les archives, les fichiers `.gz` et les dossiers.
- Les vidéos affichent une image et les PDF leur première page comme miniature. L'aperçu rapide agrandit le texte, les documents et les pages PDF
  (Ctrl+molette), et Space peut à la place passer la main à un autre programme d'aperçu, comme QuickLook.

**Recherche**
- Pendant la saisie, dans ce dossier, ses sous-dossiers ou tout l'ordinateur, avec correspondance approximative et
  filtres de type, de taille et de date ([syntaxe de recherche](#syntaxe-de-recherche)).
- Recherchez dans les fichiers, PDF et documents Office compris, dans un dossier et ses sous-dossiers.
- Les fichiers et dossiers que vous ouvrez souvent arrivent en premier dans les résultats de tout l'ordinateur.

**Fichiers**
- Copiez et déplacez avec le moteur du shell Windows, avec progression, annuler et rétablir. Les tâches sur un même
  lecteur se mettent en file d'attente et peuvent être suspendues, avec vérification facultative après la copie ou transfert à un autre programme de copie
  comme TeraCopy (expérimental). De nombreux petits fichiers entre SSD locaux sont copiés plusieurs à la fois, bien plus vite
  qu'un par un.
- Renommage par lots, « Déplacer vers un nouveau dossier », et un menu déplacer/copier/raccourci quand vous faites glisser avec le bouton droit
  de la souris ou déposez en maintenant Alt.
- Une fenêtre Propriétés qui lui est propre (Alt+Enter) : tailles, où va l'espace d'un dossier, attributs,
  application d'ouverture d'un fichier, SHA-256 et déblocage des fichiers téléchargés. Celle de Windows est à un clic.
  Un lecteur entier est compté en quelques secondes, à partir de l'index de recherche ou, avec le service de recherche, de
  la table de fichiers du lecteur, comme le fait WizTree.

**Emplacements**
- Partages réseau qui échouent vite quand un serveur est hors ligne et affichent le dernier contenu connu ;
  `\\server` liste ses partages. Emplacements SFTP et WebDAV (expérimental ; http non chiffré uniquement après que vous
  l'avez autorisé pour cet emplacement). Les lecteurs mappés et les emplacements réseau peuvent avoir leurs propres noms, conservés
  uniquement dans Arke.
- OneDrive et autres dossiers cloud avec état de synchronisation. Les aperçus ne téléchargent jamais les fichiers disponibles uniquement en ligne.
- Les téléphones et autres appareils connectés en USB apparaissent sous Ce PC : parcourez-les, ouvrez des fichiers
  et copiez-les sur le PC (en lecture seule pour l'instant, donc rien ne change sur l'appareil).
- Archives : aperçu et extraction de zip et 7z (y compris protégés par mot de passe), tar (.gz, .xz, .bz2, .zst) et RAR, compression en zip.
  RAR et les tar xz / bzip2 / zstd nécessitent Windows 11 (ils utilisent la libarchive intégrée ;
  la 23H2 et les versions ultérieures les lisent tous).

**Windows**
- Les gros dossiers vont d'un coup dans la Corbeille sur les lecteurs locaux : 20 000 fichiers en environ un quart de
  seconde au lieu de 40 s, car Windows ne vérifie pas d'abord chaque fichier. La restauration fonctionne comme d'habitude, et
  tout ce qu'il ne peut pas garantir (lecteurs réseau, OneDrive, fichiers en cours d'utilisation, stratégies) est laissé à Windows.
  Cela peut être désactivé dans les paramètres. Les fichiers isolés prennent quelques millisecondes chacun, soit encore deux à six fois
  plus vite que Windows. Quand la Corbeille est pleine, les éléments les plus anciens laissent la place, comme dans l'
  Explorateur de fichiers, sans ralentir la suppression.
- Les mises à jour se téléchargent discrètement en arrière-plan et s'installent au prochain redémarrage d'Arke, jamais pendant
  la copie de fichiers et jamais sur une connexion limitée.
- Les menus s'ouvrent dans leurs propres fenêtres, comme les menus Windows : près du bord, ils dépassent de la fenêtre d'Arke
  au lieu d'être écrasés. Les commandes Windows que vous épinglez depuis « Plus d'options » (Git Bash,
  Terminal Windows, VS Code, 7-Zip, NanaZip...) s'affichent dès l'ouverture du menu, et Shift+clic droit
  ajoute les commandes étendues, comme dans l'Explorateur de fichiers.
- Les lanceurs et scripts (Listary, ALTRun, AutoHotkey, PowerShell) peuvent lire les fenêtres, les onglets et la
  sélection d'Arke et ouvrir des dossiers via une interface JSON ([docs/integration.md](docs/integration.md)).
- Silencieux au repos : si rien ne change à l'écran, rien n'est redessiné, y compris réduit. Les tailles de
  dossiers, l'indexation et le service de recherche s'exécutent à basse priorité dans le mode d'efficacité de Windows, et avec
  seulement l'icône de la zone de notification, Arke libère ses caches.
- Facultatif (expérimental) : ouvrir les dossiers dans Arke au lieu de l'Explorateur de fichiers (dossiers ouverts depuis d'autres
  applications compris), ainsi que « Afficher dans le dossier » des navigateurs et « Ouvrir l'emplacement du fichier » d'autres applications.
  Cela enregistre Arke comme gestionnaire de dossiers de votre compte et s'annule quand vous le désactivez.
  L'Explorateur de fichiers que vous lancez vous-même (Win+E, la barre des tâches, Démarrer) reste l'Explorateur de fichiers, sauf si vous
  activez aussi « Win+E et l'icône de l'Explorateur de fichiers ouvrent aussi Arke ».
- Prise en charge des lecteurs d'écran, versions x64 et ARM64 (testées toutes deux sur du matériel réel),
  liste de raccourcis de la barre des tâches, éjection USB sécurisée, zone de notification, sauvegarde des paramètres. Anglais, chinois simplifié et
  traditionnel, japonais, allemand, espagnol, portugais brésilien, russe, français et coréen (les corrections de
  formulation sont les bienvenues dans les tickets).

Les fonctionnalités *expérimentales* sont couvertes par des tests automatisés et des serveurs de test locaux, mais pas encore largement
utilisées ; voir le [journal des modifications](CHANGELOG.md). Les retours dans les tickets sont les bienvenus.

## Performances

<p align="center"><img src=".github/assets/responsive.gif" alt="Arke ouvrant un dossier de 100 000 fichiers, le faisant défiler, le retriant et le filtrant en même temps, puis signalant un serveur hors ligne en moins d'une seconde pendant que la navigation continue (temps réel)"></p>

<p align="center"><img src=".github/assets/search-compare.gif" alt="Recherche d'un fichier sur tout C: dans l'Explorateur de fichiers, Files et Arke (vitesse 3× ; le chronomètre affiche des secondes réelles)"></p>

<p align="center"><img src=".github/assets/delete-compare.gif" alt="Envoi du même dossier de 20 000 fichiers (2,48 Go) dans la Corbeille : Arke en 0,2 s, l'Explorateur de fichiers en 47,3 s, puis restauration depuis la Corbeille (vitesse 5× ; les chronomètres affichent des secondes réelles)"></p>

| | Arke | Pour comparaison |
| --- | --- | --- |
| Construire l'index de tout le disque à partir de zéro (environ 4 millions de fichiers) | environ 10 s, environ 130 Mo de mémoire ensuite | Everything 1.4.1 : 21 s, environ 400 Mo |
| Trouver un fichier n'importe où sur C: | les résultats apparaissent pendant la saisie | Files 4.3 : environ 26 s · Explorateur de fichiers : aucun résultat après 30 s* |
| Ouvrir un dossier de 100 000 fichiers | environ 0,7 s, 128 Mo | File Pilot 0.8.5 : 1,0–1,4 s, 563 Mo · Explorateur de fichiers : 2–3 s |
| Envoyer 20 000 fichiers (2,48 Go) dans la Corbeille | 0,2 s | Explorateur de fichiers : 47,3 s |

\* Le fichier se trouvait en dehors des dossiers indexés par la Recherche Windows. Dans ceux-ci, l'Explorateur de fichiers trouve les fichiers
bien plus vite.

<details>
<summary>Comment cela a été mesuré</summary>

Un PC : Intel i9-13900, 64 Go de RAM, Samsung 990 PRO NVMe, Windows 11 (build 26200), avec
l'analyse antivirus en temps réel activée, ce qui ralentit tous les programmes. Les caches du système de fichiers étaient chauds.

- **Index** : le service de recherche d'Arke lisant la table de fichiers maîtresse de NTFS, dans un profil neuf ;
  Everything 1.4.1 Lite avec son service, taille de fichier et date de modification indexées (valeurs par défaut), après
  suppression de sa base de données. Les chiffres d'Arke viennent de `arke --bench index`, ceux d'Everything de son journal
  de débogage ; la mémoire est le working set une fois l'indexation terminée.
- **Recherche** : chaque programme a été lancé dans `C:\` et a cherché le même nom de fichier ; le chronomètre démarre
  au début de la saisie. L'Explorateur de fichiers et Files s'appuient sur la Recherche Windows pour les dossiers indexés et parcourent
  le disque ailleurs.
- **Dossier** : un dossier de 100 000 fichiers générés (`cargo run -p genfiles -- 100000`), ouvert depuis un
  démarrage à froid de chaque programme ; médiane de trois exécutions après un échauffement, chronométrée jusqu'à ce que la fenêtre cesse de
  changer. File Pilot (bêta gratuite) figure uniquement dans ce test : il n'a pas encore de recherche sur tout le disque.
- **Corbeille** : le même dossier (20 000 fichiers dans 20 dossiers, 2,48 Go) envoyé dans la Corbeille
  depuis chaque programme en une seule prise, chronométré de Supprimer jusqu'à la disparition du dossier de la liste. Arke utilise sa
  Corbeille rapide (activée par défaut pour les lecteurs locaux) ; les deux restaurent depuis la Corbeille Windows
  comme d'habitude.

Vos chiffres seront différents. Arke consigne ses propres durées dans `%LOCALAPPDATA%\Arke\arke.log`.

Lancez `arke --bench index` pour mesurer l'index sur votre machine.

</details>

## Installation

Téléchargez depuis [Releases](https://github.com/Koimsurai/Arke/releases). Les deux téléchargements sont le même
Arke, avec les mêmes fonctionnalités et mises à jour, et les deux conservent les paramètres dans `%APPDATA%\Arke` :

- **Portable**, `arke-<version>.exe` : un seul exe sans runtime qui s'exécute depuis n'importe quel dossier. Rien
  n'est installé : il n'apparaît donc ni dans le menu Démarrer ni dans Paramètres › Applications ; Paramètres › À propos et mises à jour › **Supprimer Arke
  de ce PC** le supprime.
- **Programme d'installation**, `arke-<version>-setup.exe` : installe Arke pour votre compte sans approbation d'administrateur,
  ou pour tous les utilisateurs dans Program Files, et l'ajoute au menu Démarrer et à Paramètres › Applications,
  d'où vous pouvez le désinstaller.

Sur les PC ARM64, utilisez les fichiers `-arm64` (`arke-<version>-arm64.exe`,
`arke-<version>-arm64-setup.exe`).

Avec [Scoop](https://scoop.sh) :

```bash
scoop bucket add arke https://github.com/Koimsurai/scoop-bucket
scoop install arke/arke
```

Scoop le tient ensuite à jour (`scoop update arke`), et Arke lui laisse ce travail.

Les builds ne sont pas encore signées, SmartScreen peut donc demander une confirmation la première fois.
La signature via SignPath Foundation est en cours, voir la
[politique de signature du code](#politique-de-signature-du-code).

Arke consulte GitHub à la recherche d'une nouvelle version environ une fois par heure et n'en installe une que lorsque vous le décidez
(Paramètres › À propos et mises à jour). Les mises à jour sont signées : Arke n'installe que des fichiers signés avec sa propre clé. Là où
GitHub est lent, vous pouvez y définir une route de téléchargement (voir [Confidentialité](#confidentialité)).

<details>
<summary><b>Service optionnel en arrière-plan</b></summary>

Paramètres › Recherche › Mises à jour en direct installe un petit service Windows, avec l'approbation d'un administrateur.
Il ne lit que le journal des modifications et la table de fichiers maîtresse du système de fichiers, jamais le contenu des fichiers, et
ne signale jamais de noms dans les dossiers de profil d'autres utilisateurs. Vous pouvez le supprimer au même endroit.

</details>

## Syntaxe de recherche

Saisissez dans la zone de recherche (Ctrl+F). Le volet en dessous choisit la portée (ce dossier, sous-dossiers ou
tout l'ordinateur) et les filtres ; Tab y donne accès. Ce dossier est filtré de façon approximative : `rprt`
trouve donc `report`. Les sous-dossiers et tout l'ordinateur listent les noms qui contiennent les mots tels que saisis ;
les noms qui n'ont que leurs lettres dans l'ordre attendent sous « Résultats similaires » jusqu'à ce qu'on l'ouvre, et
s'affichent aussitôt quand rien ne correspond tel quel. Commencez par `'` (`'report`) pour n'avoir que les correspondances exactes.
Les filtres peuvent aussi être saisis et combinés :

| Filtre | Exemple | Signification |
| --- | --- | --- |
| `type:` | `type:image;video`, `type:folder` | Type de fichier : folder, document, image, audio, video, archive, code, app |
| `ext:` ou `*.` | `ext:pdf;docx`, `*.png` | Extension de fichier |
| `size:` | `size:>10mb`, `size:1mb..10mb`, `size:large` | Taille du fichier (`empty`, `tiny`, `small`, `medium`, `large`, `huge`, `gigantic` comme dans Everything) |
| `dm:` | `dm:today`, `dm:7d`, `dm:2026-11`, `dm:>2026-01-01` | Date de modification : un mot-clé, les N dernières heures/jours/semaines, ou un intervalle de dates |
| `file:` / `folder:` | `folder: photos` | Uniquement les fichiers ou uniquement les dossiers |
| `folder\name` | `docs\report` | Nom dans un dossier dont le nom correspond à `docs` |
| `content:` | `content:"due date"` | Texte dans les fichiers, PDF et documents Office compris (ce dossier et ses sous-dossiers) |

Avec des filtres mais sans nom (`ext:pdf dm:7d`), les résultats sont listés du plus récent au plus ancien. Les mots-clés de date
fonctionnent aussi dans la langue de l'interface (今天, 本周, 本週…). Sur tout l'ordinateur, ce que vous ouvrez souvent
est classé plus haut ; désactivez-le ou effacez-le dans Paramètres › Recherche.

## Clavier

<details>
<summary>Raccourcis</summary>

| Touches | Action |
| --- | --- |
| Ctrl+T | Aller à un dossier (emplacements récents, onglets ouverts et chemins) |
| Ctrl+Shift+P | Palette de commandes : recherchez n'importe quelle commande et exécutez-la ; tous les raccourcis sont modifiables dans Paramètres › Raccourcis clavier |
| Ctrl+N | Nouvelle fenêtre sur le dossier actuel |
| Ctrl+W · Ctrl+Shift+T | Fermer l'onglet (en affichage divisé, le côté actif) · rouvrir l'onglet fermé |
| Ctrl+Tab · Ctrl+Shift+Tab · Ctrl+1…9 | Changer d'onglet |
| Ctrl+Shift+S · Ctrl+Shift+D | Double volet : navigation synchronisée · comparer les dossiers |
| Alt+C · Alt+M | Affichage divisé : copier · déplacer la sélection vers l'autre volet |
| Ctrl+F · Ctrl+Shift+F · Ctrl+K | Rechercher dans ce dossier · dans ce dossier et ses sous-dossiers · dans tout l'ordinateur ; Tab donne accès à la portée et aux filtres |
| Ctrl+L · Alt+D | Modifier le chemin |
| F6 · Shift+F6 | Zone suivante · précédente : liste de fichiers, barre latérale, barre de chemin, barre d'outils, zone de recherche |
| Tab · Shift+Tab | Arrêt suivant · précédent : chaque liste de fichiers (donc aussi l'autre volet), barre latérale, barre de chemin, chaque bouton de la barre d'outils, zone de recherche |
| Alt+← · Alt+→ · Alt+↑ | Précédent · suivant · monter d'un niveau |
| F5 · Ctrl+R | Actualiser |
| Space | Aperçu rapide |
| F2 | Renommer (plusieurs éléments sélectionnés : les renomme tous) |
| Shift+F10 | Menu contextuel |
| Ctrl+Shift+N | Nouveau dossier |
| Ctrl+C · Ctrl+X · Ctrl+V | Copier · couper · coller, partagé avec l'Explorateur de fichiers |
| Ctrl+Shift+C | Copier le chemin |
| Ctrl+Z · Ctrl+Y ou Ctrl+Shift+Z | Annuler · rétablir la dernière opération sur les fichiers |
| Ctrl+Shift+A | Ajouter à l'étagère |
| Suppr · Shift+Suppr | Envoyer à la Corbeille · supprimer définitivement |
| Ctrl+H | Afficher les éléments masqués |
| Ctrl+Shift+1…4 · Ctrl+Shift+6 | Icônes, de très grandes à petites · affichage Détails |
| Ctrl+, | Paramètres |

</details>

## Accessibilité

Arke fonctionne avec les lecteurs d'écran de Windows via UI Automation, l'interface qu'utilisent
Narrator et NVDA ; JAWS devrait aussi fonctionner. Il a été vérifié avec NVDA et avec des outils UI
Automation. Les retours de personnes qui utilisent un lecteur d'écran tous les jours sont très bienvenus,
y compris pour d'autres lecteurs d'écran.

Ce qui fonctionne, au clavier et avec un lecteur d'écran : la liste de fichiers, la barre latérale, les onglets, la barre de
chemin, la barre d'outils, la recherche, les Paramètres, les menus et la fenêtre Propriétés. F6 et Shift+F6 passent d'une
zone à l'autre. Certaines boîtes de dialogue n'ont pas encore été vérifiées.

Le [guide du clavier](docs/keyboard.md) (en anglais) liste tous les raccourcis par zone. Si quelque chose est
inaccessible ou n'est pas annoncé, [ouvrez un ticket](https://github.com/Koimsurai/Arke/issues) en indiquant
votre lecteur d'écran et sa version.

## FAQ

<details>
<summary><b>L'AGPL me concerne-t-elle si je l'utilise simplement, à la maison ou au travail ?</b></summary>

Non. La licence n'ajoute des obligations que si vous distribuez un Arke modifié (ou le proposez via un
réseau) ; l'utiliser, y compris dans une entreprise, n'en entraîne aucune.

</details>

<details>
<summary><b>Qu'est-ce que cela change sur mon système ?</b></summary>

Rien, sauf si vous le demandez. Installer le service de recherche optionnel (avec votre approbation) l'enregistre
auprès de Windows, qui conserve les services sous
`HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\ArkeIndex`. En dehors de cela, la seule modification du registre
est le paramètre facultatif « Ouvrir les dossiers dans Arke », qui enregistre Arke comme gestionnaire de dossiers de votre compte Windows, uniquement sous
`HKEY_CURRENT_USER\Software\Classes` : les verbes `open` et `explore` de `Folder` (de sorte que chaque dossier
ouvert par le shell, « Afficher dans le dossier » des navigateurs et des éditeurs compris, lance Arke au lieu de l'Explorateur de
fichiers ; ce qu'Arke ne peut pas afficher, comme le Panneau de configuration, est transmis directement à l'Explorateur) et, uniquement
avec « Win+E et l'icône de l'Explorateur de fichiers ouvrent aussi Arke », le gestionnaire de Win+E. Ce qui s'y trouvait auparavant
est enregistré dans `%APPDATA%\Arke\folder-handler-backup.json` et remis exactement en place quand vous désactivez le
paramètre ou lancez `arke --restore-explorer`. Les programmes exécutés en tant qu'administrateur (« Ouvrir l'emplacement du fichier »
du Gestionnaire des tâches, par exemple) ne lisent pas les enregistrements par utilisateur : activer le paramètre demande donc aussi une fois
l'approbation d'un administrateur pour enregistrer la classe COM d'ouverture de dossier d'Arke sous
`HKEY_LOCAL_MACHINE\Software\Classes` (`CLSID` et `AppID` `{8F3B6C21-4E7A-4D2B-9C5E-A1D04F7E3340}`,
avec « exécuter en tant qu'utilisateur connecté », de sorte qu'Arke ne s'exécute jamais en tant qu'administrateur) ; le programme d'installation pour tous les utilisateurs
l'écrit lui-même. En cas de refus, seuls ces programmes continuent d'utiliser l'Explorateur de fichiers ; désactiver le paramètre
ou supprimer Arke demande à le supprimer de nouveau. Arke surveille aussi les nouvelles fenêtres de l'Explorateur pour
les cas que l'enregistrement ne couvre pas, comme `explorer.exe /select,...`. Sur les PC où Windows
envoie Win+E directement à l'Explorateur de fichiers sans consulter l'enregistrement (un changement que Windows déploie
depuis fin 2026), Arke prend Win+E avec un hook clavier pendant qu'il s'exécute en arrière-plan :
il ne réagit à E que lorsqu'une touche Windows est maintenue et n'enregistre rien. Les paramètres se trouvent dans `%APPDATA%\Arke`, l'index de recherche, le journal et les
mises à jour téléchargées dans `%LOCALAPPDATA%\Arke`. « Démarrer à l'ouverture de session Windows » est un raccourci dans votre dossier
Démarrage, et « Afficher Arke dans le menu Démarrer » un raccourci dans le dossier de votre menu Démarrer. Les mots de passe des emplacements SFTP et WebDAV vont dans le Gestionnaire d'informations d'identification Windows, et uniquement quand
vous cochez « Mémoriser ». Le service de recherche optionnel et la classe pour les programmes exécutés en tant
qu'administrateur ci-dessus sont les seules parties qui nécessitent l'approbation d'un administrateur. Le programme d'installation, si vous l'utilisez, ajoute l'entrée de désinstallation que Windows liste dans Paramètres › Applications
(pour votre compte, ou pour tous les utilisateurs si vous l'installez ainsi) et ne demande l'approbation que pour une
installation pour tous les utilisateurs.

</details>

<details>
<summary><b>Comment le supprimer complètement ?</b></summary>

Paramètres › À propos et mises à jour › **Supprimer Arke de ce PC**. Cela supprime le service de recherche si vous l'avez installé
(Windows demande l'approbation d'un administrateur pour cette partie), les raccourcis du menu Démarrer et de « Démarrer à l'ouverture de session
Windows », les mots de passe SFTP et WebDAV enregistrés, la liste de raccourcis, `%LOCALAPPDATA%\Arke`, `%APPDATA%\Arke`
(sauf si vous cochez « Conserver mes paramètres ») et enfin l'exe lui-même, puis affiche ce qui a été supprimé.

Depuis un terminal ou un script : `arke --uninstall`, avec `--keep-settings`, `--quiet` (sans boîtes de dialogue,
uniquement l'invite d'administrateur pour le service) ou `--dry-run` (liste seulement ce qui serait supprimé).
Installé avec Scoop ou winget (une fois Arke disponible sur winget) ? `arke --uninstall` laisse l'exe au gestionnaire de paquets ; supprimez-le
avec `scoop uninstall arke` ou `winget uninstall Koimsurai.Arke`.

Cela désactive aussi « Ouvrir les dossiers dans Arke » et remet en place le gestionnaire de dossiers précédent. Vous préférez supprimer Arke à la main ? Désactivez ce paramètre (ou lancez `arke --restore-explorer`) **avant** de supprimer l'exe, pour que les dossiers continuent de s'ouvrir dans l'Explorateur de fichiers.

</details>

<details>
<summary><b>Pourquoi SmartScreen ou mon antivirus m'avertit-il ?</b></summary>

Les builds ne sont pas encore signées, et un nouvel exe non signé n'a aucune réputation auprès de SmartScreen.
Chaque version est accompagnée, dans ses notes, d'une somme de contrôle SHA-256 et d'une analyse VirusTotal des exe, et vous
pouvez toujours le compiler vous-même depuis les sources. Pour les versions postérieures à la 0.1.0,
`gh attestation verify arke-<version>.exe -R Koimsurai/Arke` confirme qu'un exe a été compilé par le workflow de publication de ce dépôt.

Certains antivirus bloquent chaque nouvelle version jusqu'à ce que vous l'autorisiez. S'il arrête la nouvelle version
quand Arke redémarre après une mise à jour, Arke remet en place la version que vous aviez et vous le signale ; autorisez
`arke.exe` dans votre antivirus et relancez la mise à jour.

</details>

<details>
<summary><b>Y aura-t-il une version pour Linux ou macOS ?</b></summary>

Pas encore. `crates/core` est en grande partie indépendant de la plateforme, mais les parties qui rendent Arke rapide sous
Windows (l'index MFT, l'intégration au shell) sont propres à Windows. Dites-moi dans un ticket ce dont vous
auriez besoin.

</details>

## Ce qu'Arke ne fera pas

Certaines demandes reviennent sans cesse, et la réponse est tranchée. Voici ce qu'Arke ne fera
pas, pourquoi, et quoi utiliser à la place, pour que vous n'ayez pas à ouvrir un ticket et attendre la même
réponse. Les tickets qui demandent ces choses sont fermés avec un lien vers cette section.

### Des plugins ou extensions qui s'exécutent dans Arke

Arke remplace un programme que vous ouvrez des centaines de fois par jour. Quand du code à l'intérieur se comporte mal, se fige
ou plante, c'est Arke qui semble cassé, et on ne peut pas savoir à qui appartenait le code. Une API de plugins
devrait aussi rester compatible pendant des années, et avec un seul mainteneur, elle freinerait chaque modification du
code d'Arke lui-même. C'est pourquoi même les extensions de menu contextuel que Windows charge lui-même s'exécutent dans un
processus séparé, jamais dans Arke. Un bac à sable n'y change rien : les commandes, volets et paramètres d'un plugin
vivraient toujours dans les menus, la barre latérale et les opérations sur les fichiers d'Arke.

**À la place :** les autres programmes travaillent avec Arke de l'extérieur, via l'
[API d'intégration](docs/integration.md) (lire ce qu'Arke affiche, ouvrir un dossier, exécuter une commande), comme
les lanceurs et les scripts travaillent avec Everything. Ajouts prévus : une recherche en lecture seule dans l'
index d'Arke, des notifications quand le dossier ou la sélection change, et des commandes personnalisées qui exécutent un programme
de votre choix sur les fichiers sélectionnés depuis le menu contextuel ou la barre d'outils. Vers la 1.0, il y aura aussi
un endroit qui rassemblera les outils de la communauté construits dessus.

### Injecter du code dans d'autres programmes

Arke n'injecte pas de code dans d'autres processus et ne remplace pas les composants propres à Windows. Il ne
remplacera donc pas les boîtes de dialogue Ouvrir et Enregistrer des autres applications : ces boîtes de dialogue s'exécutent dans chaque application, et
Windows n'offre aucun moyen pris en charge de les remplacer par un autre programme. Tous les outils qui le font enregistrent
leur propre DLL à la place de celle du système, et les logiciels de sécurité y voient un détournement.

### S'exécuter seul en tant qu'administrateur

Arke ne s'élève pas lui-même : il s'exécute avec des droits normaux, et même quand quelque chose le lance en tant qu'
administrateur, il redémarre avec des droits normaux. Un programme exécuté en tant qu'administrateur, et chaque
extension de shell qu'il charge, peut tout modifier sur votre PC, et un gestionnaire de fichiers reste ouvert toute la journée. Quand
une opération nécessite des droits d'administrateur (coller dans Program Files, par exemple), Arke les demande à Windows (UAC)
pour cette seule opération, et elle s'exécute en dehors d'Arke.

### Une prise en charge spéciale pour un seul programme

Arke n'a aucun code écrit pour une application, un lanceur ou un client de synchronisation en particulier. Tous les outils reçoivent la même
API d'intégration et les mêmes mécanismes Windows : la mise à jour d'un outil ne peut donc pas casser Arke et tous les
outils sont traités de la même façon.

### Un accès réseau que vous n'avez pas demandé

Arke ne se connecte qu'aux endroits que vous ajoutez (partages réseau, SFTP, WebDAV) et à GitHub pour rechercher des
mises à jour, ce que vous pouvez désactiver (voir [Confidentialité](#confidentialité)). Les téléchargements sont vérifiés par leur signature. Il n'y a pas de
télémétrie, et tout ce qui enverrait des données à un service tiers est désactivé tant que vous ne l'activez pas.

### Un navigateur web

Pas de navigateur intégré : pas de pages web dans la barre d'adresse, ni d'aperçus HTML qui exécutent la page. Un
moteur de navigateur ajouterait beaucoup de taille, de mémoire et de surface d'attaque à chaque fenêtre d'Arke.

### Un paramètre pour chaque préférence

Les paramètres sont ajoutés quand les habitudes des gens se divisent nettement et qu'il n'y a pas d'autre moyen, pas pour transformer chaque
détail en option. La façon dont je pèse les suggestions d'interface et de design est décrite dans
[About UI and design suggestions](https://github.com/Koimsurai/Arke/discussions/620).

### Tout ce qui ralentit Arke

La vitesse est la raison d'être d'Arke. Une fonctionnalité qui coûte du temps à chaque dossier, chaque clic droit ou
chaque démarrage n'entre pas, même derrière un paramètre. Le travail qui peut attendre s'exécute en arrière-plan.

### Les pull requests (pour l'instant)

Arke n'accepte pas encore de pull requests (voir [CONTRIBUTING](CONTRIBUTING.md)) ; je prévois de les ouvrir
vers la 1.0. D'ici là, un ticket qui décrit le problème, ou l'endroit du code où vous en avez trouvé la
cause, aide davantage.

## Signaler un problème

Le plus simple est depuis Arke : **Paramètres › À propos et mises à jour › Signaler un problème › Ouvrir un ticket sur GitHub**.
Il renseigne vos versions d'Arke et de Windows, les principaux paramètres et les dernières lignes du journal, sans vos
noms de compte, d'ordinateur, de serveur et de fichiers. Vous pouvez aussi copier le rapport ou l'enregistrer dans un
fichier et l'envoyer autrement, et **Afficher le fichier journal** ouvre le journal lui-même.

Si Arke ne démarre pas, le journal se trouve dans `%LOCALAPPDATA%\Arke\arke.log`.

## Compiler depuis les sources

Il vous faut Windows 10 ou 11, les outils de build MSVC et rustup ; la version de la chaîne d'outils est fixée dans
`rust-toolchain.toml` et installée automatiquement.

```bash
cargo arke                     # run
cargo arke -- "C:\Windows"     # open a folder
cargo nextest run --workspace  # tests
cargo lint                     # clippy, as strict as CI
```

| Chemin | |
| --- | --- |
| `crates/core` | Modèle indépendant de la plateforme : listage, tri, filtrage, recherche, index |
| `crates/formats` | Formats de fichiers pour les aperçus et la recherche dans le contenu : Office, Markdown, EXIF, encodages de texte, coloration |
| `crates/app` | L'application GPUI et le code Windows qui en a besoin |
| `crates/platform` | La couche du système d'exploitation, sans l'application : opérations sur les fichiers, menus du shell, lecteurs, Corbeille (Windows uniquement pour l'instant) |
| `crates/ui` | Le système de design et les widgets GPUI : thème, icônes, animations, champ de texte, fenêtres contextuelles |
| `crates/indexd` | Le service optionnel en arrière-plan (MFT et journal USN) |
| `crates/notes` | Notes de version : le format des changesets et les journaux des modifications (la page Nouveautés et xtask) |
| `tools/xtask` | Outils de publication : changesets, gestion des versions, empaquetage, publication |

Arke n'accepte pas de pull requests pour l'instant, mais les rapports de bugs et les idées sont très bienvenus sous forme de
[tickets](https://github.com/Koimsurai/Arke/issues). Voir [CONTRIBUTING.md](CONTRIBUTING.md) pour
les conventions et le processus de publication.

## Remerciements

Arke est construit sur [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), le framework
d'interface de l'éditeur Zed, et sur les crates open source listés dans
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). La syntaxe de recherche suit
[Everything](https://www.voidtools.com/), l'apparence doit beaucoup à l'application
[Files](https://files.community/), et la barre latérale d'onglets est un clin d'œil au navigateur Arc.

Merci à la communauté [LINUX DO](https://linux.do).

Le nom vient de la mythologie grecque : Arke est la sœur jumelle d'Iris, toutes deux messagères ailées.

## Politique de signature du code

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/) (signature de code gratuite fournie par SignPath.io, certificat émis
par SignPath Foundation).

- Auteurs des commits et relecteurs : [Koimsurai](https://github.com/Koimsurai)
- Approbateurs : [Koimsurai](https://github.com/Koimsurai)

Seuls les exe compilés par le workflow de publication de ce dépôt sur GitHub Actions à partir d'un commit
étiqueté sont signés, et chaque version est approuvée à la main avant d'être signée.

## Confidentialité

Arke ne collecte ni n'envoie aucune donnée vous concernant ou concernant vos fichiers. Il ne se connecte à Internet que pour
consulter GitHub à la recherche d'une nouvelle version (environ une fois par heure, désactivable dans Paramètres › À propos et mises à jour), pour
en télécharger une quand vous choisissez de l'installer, et pour atteindre les partages réseau et les emplacements SFTP et WebDAV
que vous ouvrez vous-même.

Si GitHub est lent ou bloqué là où vous êtes, Paramètres › À propos et mises à jour › Mises à jour ›
Route de téléchargement fait passer les vérifications et les téléchargements de mises à jour par un miroir (une adresse
`https://` placée devant celle de GitHub) ou un proxy HTTP (`hôte:port`) de votre choix. Arke n'en fournit
aucun et n'en utilise un que si vous le saisissez. Celui qui l'exploite voit votre adresse IP et la version d'
Arke que vous recherchez ou téléchargez ; rien d'autre n'y passe. En cas d'échec, Arke interroge GitHub directement et l'indique
sous le paramètre. Arke n'installe que des téléchargements signés avec sa propre clé : un miroir ou un proxy ne peut donc pas glisser
une version modifiée ou plus ancienne.

## Licence

[AGPL-3.0](LICENSE). Les mentions relatives aux tiers sont dans [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), et
les textes complets des licences des dépendances incluses dans l'exe dans
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md) (aussi sous Paramètres › À propos et mises à jour › Licences).
