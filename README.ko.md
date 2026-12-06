<p align="center"><img src="crates/app/assets/brand/arke.svg" width="96" alt="Arke 로고"></p>

<h1 align="center">Arke</h1>

<p align="center"><b>멈추지 않는 Windows용 파일 탐색기.</b><br>
GPU 렌더링, Rust로 작성, 작은 exe 하나.</p>

<p align="center">
  <a href="https://github.com/Koimsurai/Arke/releases"><img src="https://img.shields.io/github/v/release/Koimsurai/Arke?label=download" alt="최신 릴리스"></a>
  <a href="https://github.com/Koimsurai/Arke/actions/workflows/ci.yml"><img src="https://github.com/Koimsurai/Arke/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4" alt="Windows 10 및 11">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-blue" alt="AGPL-3.0"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.de.md">Deutsch</a> · <a href="README.es.md">Español</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.ru.md">Русский</a> · <a href="README.fr.md">Français</a> · <b>한국어</b></p>

<p><b>다운로드</b> (Windows 10 및 11) · <a href="https://github.com/Koimsurai/Arke/releases">모든 릴리스</a></p>

| | x64 | ARM64 |
| --- | --- | --- |
| **설치 프로그램** | [arke-setup.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke-setup.exe) | [arke-arm64-setup.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke-arm64-setup.exe) |
| **휴대용** | [arke.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke.exe) | [arke-arm64.exe](https://github.com/Koimsurai/Arke/releases/latest/download/arke-arm64.exe) |

- **멈추지 않습니다.** 목록 표시, 정렬, 미리 보기 이미지, 검색, 파일 작업이 창을 막지 않습니다.
- **무엇이든 즉시 찾습니다.** 드라이브의 파일 이름 인덱스가 열자마자 최신 상태입니다.
- **대량 파일 작업도 빠릅니다.** 파일 2만 개를 0.2초 만에 휴지통으로 보내며, 진행률 표시·일시 중지·실행 취소를 지원합니다.

<p align="center"><img src=".github/assets/preview.png" alt="미리 보기 창이 열린 상태로 폴더를 표시하는 Arke"></p>

## Arke를 선택하는 이유

**항상 빠르게 반응합니다.** 목록 표시, 정렬, 미리 보기 그림, 폴더 크기, 검색, 파일 작업이
모두 UI 스레드 밖에서 실행됩니다. 응답 없는 네트워크 공유나 파일이 100,000개인 폴더가 있어도
스크롤, 입력, 탭 전환이 멈추지 않습니다.

**무엇이든 즉시 찾습니다.** Arke는 로컬 드라이브의 파일 이름 인덱스를 유지합니다.
선택 사항인 백그라운드 서비스를 사용하면 NTFS 마스터 파일 테이블을 직접 읽어 수백만 개의
파일을 몇 초 만에 인덱싱하고 변경 저널을 따라가므로, 열 때는 이미 인덱스가 최신 상태입니다.

**파일 작업 때문에 기다리지 않습니다.** 파일 20,000개가 들어 있는 폴더를 파일 탐색기에서는
47초 걸리던 것을 0.2초 만에 휴지통으로 보내며, 복원도 평소처럼 됩니다. 복사와 이동은 진행률을
표시하고, 같은 드라이브에서는 차례를 기다리며, 일시 중지와 실행 취소도 할 수 있습니다.

**여러 폴더를 동시에 다루는 작업에 맞게 만들었습니다.** 탭은 세로 사이드바에 놓이며, 고정하거나
이름을 붙인 작업 영역으로 저장할 수 있습니다. 모든 탭을 두 창으로 나누어 동기화하여 탐색하거나
내용을 비교할 수 있고, 파일을 탭, 즐겨찾기, 경로 구간으로 끌어 놓으면 바로 그 위치로
이동하거나 복사됩니다.

**시스템에 안전합니다.** Arke에는 원격 분석이 없습니다. 설치할 때 Windows에 등록되는 선택 사항인
검색 서비스를 제외하면, Arke가 레지스트리에 쓰는 경우는 'Arke에서 폴더 열기'를 켰을 때뿐입니다.
이때 Arke는 Windows 계정의 폴더 처리기로 자신을 등록하며(`HKEY_CURRENT_USER\Software\Classes` 아래에만),
설정을 끄면 모두 원래대로 돌아갑니다. 다른 프로그램의 셸 확장은 별도의 프로세스에서 실행되므로
결함이 있는 확장이 Arke를 중단시킬 수 없습니다.

Arke가 도움이 되었다면 GitHub에서 ⭐를 눌러 다른 사람들이 찾을 수 있게 도와주세요.

Arke는 [阮一峰의 기술 주간지 #420](https://www.ruanyifeng.com/blog/2026/11/weekly-issue-420.html)에 소개되었고, [awesome-rust](https://github.com/rust-unofficial/awesome-rust), [awesome-gpui](https://github.com/zed-industries/awesome-gpui), AlternativeTo에 등록되어 있습니다.

<p><a href="https://alternativeto.net/software/arke/about/?utm_source=badge&utm_medium=referral"><img src="https://alternativeto.net/static/badges/badge-compact-color.svg" alt="AlternativeTo의 Arke" height="40"></a></p>

## 기능

<table>
  <tr>
    <td width="50%"><img src=".github/assets/split-view.png" alt="두 창으로 나눈 탭. 왼쪽은 자세히 보기, 오른쪽은 아이콘 보기"></td>
    <td width="50%"><img src=".github/assets/context-menu.png" alt="Arke의 바로 가기 메뉴"></td>
  </tr>
  <tr>
    <td>모든 탭을 두 창으로 나누어 동기화하여 탐색하거나 내용을 비교할 수 있습니다.</td>
    <td>자체적인 빠른 바로 가기 메뉴가 있으며, Windows의 전체 메뉴도 한 번의 클릭으로 열 수 있습니다.</td>
  </tr>
  <tr>
    <td width="50%"><img src=".github/assets/quick-look.png" alt="Markdown 파일을 표시하는 빠른 미리 보기"></td>
    <td width="50%"><img src=".github/assets/properties.png" alt="폴더의 Arke 속성 창"></td>
  </tr>
  <tr>
    <td>빠른 미리 보기(Space 키)는 Markdown을 GitHub과 같은 모양으로 보여 주며, 이미지, PDF, Office 파일, 코드도 표시합니다.</td>
    <td>자체 속성 창(Alt+Enter)에서 폴더의 공간이 어디에 쓰이는지 볼 수 있습니다.</td>
  </tr>
  <tr>
    <td width="50%"><img src=".github/assets/icons-light.png" alt="밝은 테마의 아이콘 보기"></td>
    <td width="50%"><img src=".github/assets/themes.png" alt="테마 및 강조 색 설정"></td>
  </tr>
  <tr>
    <td>자세히, 아이콘, 열 보기와 대부분의 파일 종류를 지원하는 미리 보기 창.</td>
    <td>밝은 테마, 어두운 테마, 어두운 회색 테마, 강조 색, 배경 색조 및 이미지.</td>
  </tr>
</table>

**탐색**
- 자세히, 아이콘(256px까지 원하는 크기, Ctrl+마우스 휠), 열 보기. 자세히 보기에서는
  폴더를 그 자리에서 펼칠 수 있고, 여러 열로 정렬하거나 열 순서를 바꾸거나 링크 대상을 표시할 수 있습니다.
  항목을 그룹화할 수 있으며, 그룹 머리글을 클릭하면 접힙니다.
- 폴더마다 보기와 정렬을 기억합니다.
- 고정하거나 작업 영역으로 저장할 수 있는 탭. 탭을 두 창으로 나누면 미리 보기를 공유하고,
  동기화된 탐색과 폴더 비교도 지원합니다. 사이드바, 홈, 주소 표시줄에서 폴더를
  가운데 클릭하거나 Ctrl+클릭하면 새 탭에서 열립니다(파일 목록에서는 Ctrl+두 번 클릭).
  Ctrl+가운데 클릭하면 열면서 그 탭으로 전환합니다.
- 검색 상자는 제목 표시줄 가운데에 있으며 활성 창을 검색합니다. 각 창에는 위로, 경로, 보기 단추가 있는
  자체 줄이 있으므로, 분할 보기에서는 양쪽이 각자의 필터를 유지합니다.
- 탭을 끌어 내면 독립된 창이 되고, 파일을 탭에 놓으면 그 폴더로 복사하거나 이동합니다.
- 즐겨찾기는 사이드바 맨 위와 홈에 타일과 목록으로 표시됩니다. 메뉴에서 폴더나 탭을
  추가하거나 끌어서 추가하세요. 끌어서 순서를 바꾸고(다른 항목이 자리를 비켜 줍니다. 스마트폰의
  앱 아이콘처럼), 밖으로 끌어 제거하고, 폴더 이름은 바꾸지 않고 즐겨찾기 이름만 바꿀 수 있습니다.
  파일 탐색기에서 빠른 실행에 고정한 폴더도 표시됩니다.
- 기본적으로 창 하나(0.7부터): 다른 앱에서 연 폴더, Win+E, Arke를 다시 시작하는 경우 모두
  마지막으로 사용한 창에 새 탭으로 추가됩니다. 설정에서 '단일 창'을 끄면 각각 별도의 창이 됩니다.
- '새 창에서 열 위치: 마지막 탭'으로 하면 Arke를 종료할 때(또는 Windows를 종료할 때) 열려 있던
  창이 탭과 함께 복원됩니다. 다른 창이 남아 있는 상태에서 닫은 창은 저장되지 않습니다.
- 스프링 로드 폴더, 서로 다른 폴더의 파일을 모으는 임시 보관함, 즐겨찾기, 최근 파일,
  드라이브, 네트워크 위치를 보여 주는 홈 페이지. 각각 자체 마우스 오른쪽 단추 메뉴가 있습니다
  (드라이브에는 꺼내기, 포맷, 디스크 정리, 속성).
- 터치패드에서 두 손가락으로 살짝 밀면 브라우저처럼 뒤로 및 앞으로 이동합니다.
- 사이드바는 가장자리를 끌어 너비를 넓힐 수 있고 아이콘만 있는 열로 접을 수도 있습니다(Ctrl+B).
  접은 상태에서 포인터를 올리면 콘텐츠 위에 겹쳐 열리도록 설정할 수도 있습니다(기본적으로 꺼짐). 즐겨찾기,
  내 PC, 네트워크는 머리글을 클릭하여 각각 접을 수 있고, 홈, 즐겨찾기, 내 PC는 숨길 수도 있습니다.
  폴더 트리는 현재 폴더를 따라갑니다. 열 보기의 열은 너비를 조정할 수 있습니다. 경로 표시줄에서 드라이브 앞의
  ›를 누르면 홈, 문서, 원하는 드라이브, 연 적이 있는 네트워크 공유로 이동합니다.
- Windows 자체 배율 위에 인터페이스 배율을 80%에서 150%까지 설정할 수 있습니다.
- 모든 명령을 실행할 수 있는 명령 팔레트(Ctrl+Shift+P)와 변경 가능한 바로 가기 키.

**미리 보기**
- 크기를 조정할 수 있는 미리 보기 창과 빠른 미리 보기(Space 키)로 이미지(SVG 포함), PDF, Word,
  Excel, PowerPoint, 구문 강조가 적용된 텍스트와 코드, Markdown, 압축 파일, `.gz` 파일,
  폴더를 표시합니다.
- 동영상은 한 프레임을, PDF는 첫 페이지를 미리 보기 그림으로 표시합니다. 빠른 미리 보기에서는 텍스트, 문서,
  PDF 페이지를 확대/축소할 수 있으며(Ctrl+휠), Space 키를 QuickLook 같은 다른
  미리 보기 프로그램에 넘길 수도 있습니다.

**검색**
- 입력하는 대로 이 폴더, 하위 폴더 또는 컴퓨터 전체를 검색합니다. 유사 일치를 지원하며
  종류, 크기, 날짜 필터도 사용할 수 있습니다([검색 구문](#검색-구문)).
- 폴더와 그 하위 폴더에 있는 파일의 내용(PDF 및 Office 문서 포함)을 검색합니다.
- 컴퓨터 전체 검색 결과에서는 자주 여는 파일과 폴더가 먼저 표시됩니다.

**파일**
- Windows 셸 엔진으로 복사와 이동을 하며 진행률, 실행 취소, 다시 실행을 지원합니다. 같은
  드라이브의 작업은 차례를 기다리며 일시 중지할 수 있고, 복사 후 확인이나 TeraCopy 같은 다른 복사
  프로그램에 넘기는 기능도 선택할 수 있습니다(실험적). 로컬 SSD 간에 작은 파일이 많을 때는 여러 개를
  동시에 복사하므로 하나씩 복사하는 것보다 훨씬 빠릅니다.
- 일괄 이름 바꾸기, '새 폴더로 이동', 마우스 오른쪽 단추로 끌거나 Alt를 누른 채 놓을 때 표시되는
  이동/복사/바로 가기 메뉴.
- 자체 속성 창(Alt+Enter): 크기, 폴더 공간의 내역, 특성, 파일을 여는 앱,
  SHA-256, 다운로드한 파일의 차단 해제. Windows 기본 속성 창도 한 번의 클릭으로 열 수 있습니다.
  드라이브 전체는 몇 초 만에 집계됩니다. 검색 인덱스에서, 검색 서비스가 있으면 드라이브의 파일
  테이블에서 WizTree와 같은 방식으로 집계합니다.

**위치**
- 서버가 오프라인일 때 즉시 실패하고 마지막으로 확인된 내용을 표시하는 네트워크 공유. `\\server`
  를 입력하면 그 공유 목록이 표시됩니다. SFTP 및 WebDAV 위치(실험적. 일반 http는 해당 위치에 대해 허용한 경우에만).
  연결된 드라이브와 네트워크 위치에 자체 이름을 붙일 수 있으며, 이름은 Arke 안에만 저장됩니다.
- 동기화 상태를 표시하는 OneDrive 및 기타 클라우드 폴더. 미리 보기에서 온라인 전용 파일을
  다운로드하지 않습니다.
- USB로 연결한 휴대폰 등의 장치는 내 PC 아래에 표시되며, 탐색, 파일 열기, PC로 복사를 할 수 있습니다
  (현재는 읽기 전용이므로 장치의 내용은 바뀌지 않습니다).
- 압축 파일: zip 및 7z(암호가 있는 것 포함), tar(.gz, .xz, .bz2, .zst), RAR의 미리 보기와 압축 풀기, zip으로 압축.
  RAR 및 xz / bzip2 / zstd tar에는 Windows 11이 필요합니다(내장 libarchive를 사용하며,
  23H2 이후에서 모두 지원됩니다).

**Windows**
- 로컬 드라이브에서는 큰 폴더도 즉시 휴지통으로 이동합니다. 파일 20,000개가 40초가 아니라 약 4분의 1초입니다.
  Windows처럼 파일 하나하나를 먼저 확인하지 않기 때문입니다. 복원은 평소처럼
  되며, 보증할 수 없는 항목(네트워크 드라이브, OneDrive, 사용 중인 파일, 정책)은 Windows에 맡깁니다.
  설정에서 끌 수 있습니다. 개별 파일은 하나당 몇 밀리초로, 그래도 Windows보다 2~6배 빠릅니다. 휴지통이
  가득 차면 파일 탐색기와 마찬가지로 오래된 항목부터 삭제하여 공간을 만들며, 삭제가 느려지지는 않습니다.
- 업데이트는 백그라운드에서 조용히 다운로드되며 다음에 Arke를 다시 시작할 때 설치됩니다.
  파일을 복사하는 중이나 종량제 연결에서는 진행되지 않습니다.
- 메뉴는 Windows 메뉴처럼 자체 창에서 열리므로 가장자리 근처에서는 Arke 창 밖으로
  나와 표시되며 찌그러지지 않습니다. '추가 옵션'에서 고정한 Windows 명령
  (Git Bash, Windows 터미널, VS Code, 7-Zip, NanaZip 등)은 메뉴가 열리는 즉시 표시되며,
  Shift+마우스 오른쪽 단추를 누르면 파일 탐색기처럼 확장 항목이 추가됩니다.
- 런처와 스크립트(Listary, ALTRun, AutoHotkey, PowerShell)는 하나의 JSON 인터페이스를
  통해 Arke의 창, 탭, 선택 항목을 읽고 폴더를 열 수 있습니다
  ([docs/integration.md](docs/integration.md)).
- 유휴 상태에서는 조용합니다. 화면에 변화가 없으면 다시 그리지 않으며 최소화한 상태에서도 마찬가지입니다. 폴더 크기,
  인덱싱, 검색 서비스는 Windows의 효율 모드에서 낮은 우선순위로 실행되며, 트레이 아이콘만 남은
  상태에서는 Arke가 캐시를 해제합니다.
- 선택 사항(실험적): 파일 탐색기 대신 Arke에서 폴더를 엽니다(다른 앱에서 연
  폴더 포함). 브라우저의 '폴더에서 보기'와 다른 앱의 '파일 위치 열기'도 지원합니다.
  Arke를 계정의 폴더 처리기로 등록하며, 끄면 원래대로 돌아갑니다.
  직접 실행하는 파일 탐색기(Win+E, 작업 표시줄, 시작)는 'Win+E와 파일 탐색기 아이콘으로도
  Arke 열기'도 켜지 않는 한 파일 탐색기로 유지됩니다.
- 화면 읽기 프로그램 지원, x64 및 ARM64 빌드(둘 다 실제 하드웨어에서 테스트됨),
  작업 표시줄 점프 목록, USB 안전 제거, 시스템 트레이, 설정 백업. 영어, 중국어 간체와
  번체, 일본어, 독일어, 스페인어, 브라질 포르투갈어, 러시아어, 프랑스어, 한국어를 지원합니다(표현 수정은
  issue로 환영합니다).

*실험적* 기능은 자동 테스트와 로컬 테스트 서버로 검증했지만 아직 널리 사용되지는 않았습니다.
[변경 내역](CHANGELOG.md)을 참조하세요. 피드백은 issue로 보내 주세요.

## 성능

<p align="center"><img src=".github/assets/responsive.gif" alt="Arke가 파일 100,000개가 있는 폴더를 열고 스크롤, 정렬, 필터링을 동시에 수행한 뒤, 탐색을 계속하면서 오프라인 서버를 1초 안에 알리는 모습(실시간)"></p>

<p align="center"><img src=".github/assets/search-compare.gif" alt="C: 전체에서 파일 하나를 파일 탐색기, Files, Arke로 검색하는 모습(3배속. 타이머는 실제 초)"></p>

<p align="center"><img src=".github/assets/delete-compare.gif" alt="파일 20,000개(2.48 GB)가 있는 같은 폴더를 휴지통으로 보내기: Arke는 0.2초, 파일 탐색기는 47.3초. 이후 휴지통에서 복원(5배속. 타이머는 실제 초)"></p>

| | Arke | 비교 대상 |
| --- | --- | --- |
| 디스크 전체 인덱스를 처음부터 생성(파일 약 400만 개) | 약 10초, 완료 후 메모리 약 130 MB | Everything 1.4.1: 21초, 약 400 MB |
| C:의 어딘가에 있는 파일 하나 찾기 | 입력하는 대로 결과 표시 | Files 4.3: 약 26초 · 파일 탐색기: 30초 후에도 결과 없음* |
| 파일 100,000개가 있는 폴더 열기 | 약 0.7초, 128 MB | File Pilot 0.8.5: 1.0~1.4초, 563 MB · 파일 탐색기: 2~3초 |
| 파일 20,000개(2.48 GB)를 휴지통으로 보내기 | 0.2초 | 파일 탐색기: 47.3초 |

\* 해당 파일은 Windows Search가 인덱싱하는 폴더 밖에 있었습니다. 인덱싱 대상 안에서는
파일 탐색기가 훨씬 빠르게 파일을 찾습니다.

<details>
<summary>측정 방법</summary>

PC 한 대: Intel i9-13900, 64 GB RAM, Samsung 990 PRO NVMe, Windows 11(빌드 26200).
실시간 바이러스 검사는 켜 둔 상태이며 모든 프로그램을 느리게 합니다. 파일 시스템
캐시는 워밍업된 상태였습니다.

- **인덱스**: Arke의 검색 서비스가 NTFS 마스터 파일 테이블을 읽는 방식으로, 새 프로필에서
  측정. Everything 1.4.1 Lite는 서비스와 함께, 파일 크기와 수정한 날짜를 인덱싱(기본값),
  데이터베이스를 삭제한 뒤 측정. Arke의 수치는 `arke --bench index`에서, Everything의 수치는 디버그 로그에서
  가져왔으며, 메모리는 인덱싱 완료 후의 작업 집합입니다.
- **검색**: 각 프로그램을 `C:\`에서 실행하고 같은 파일 이름을 검색했으며, 타이머는 입력을 시작한
  시점부터 시작합니다. 파일 탐색기와 Files는 인덱싱된 폴더에서는 Windows Search에 의존하고 그 밖에서는
  디스크를 검색합니다.
- **폴더**: 생성한 파일 100,000개의 폴더(`cargo run -p genfiles -- 100000`)를 각
  프로그램을 콜드 스타트한 뒤 열어 측정했습니다. 워밍업 후 세 번 실행한 중앙값이며, 창의 변화가 멈출
  때까지를 쟀습니다. File Pilot(무료 베타)은 이 테스트에만 포함됩니다. 디스크 전체 검색 기능이 아직 없기 때문입니다.
- **휴지통**: 같은 폴더(폴더 20개에 파일 20,000개, 2.48 GB)를 각 프로그램에서 한 번에
  휴지통으로 보내고, 삭제를 누른 시점부터 폴더가 목록에서 사라질 때까지를 쟀습니다. Arke는 빠른 휴지통
  (로컬 드라이브에서는 기본적으로 켜짐)을 사용했으며, 둘 다 Windows 휴지통에서 평소처럼 복원할 수 있습니다.

사용하는 환경에서는 수치가 다를 수 있습니다. Arke는 자체 측정 시간을 `%LOCALAPPDATA%\Arke\arke.log`에 기록합니다.

사용 중인 컴퓨터에서 인덱스를 측정하려면 `arke --bench index`를 실행하세요.

</details>

## 설치

[Releases](https://github.com/Koimsurai/Arke/releases)에서 다운로드합니다. 두 다운로드 모두
같은 Arke이며 기능과 업데이트도 같고, 설정은 둘 다 `%APPDATA%\Arke`에 저장됩니다.

- **포터블 버전**, `arke-<version>.exe`: 런타임이 필요 없는 단일 exe로, 어느 폴더에서나 실행할 수 있습니다.
  아무것도 설치되지 않으므로 시작 메뉴에도 설정 › 앱에도 나타나지 않습니다. 설정 › 정보 ›
  **이 PC에서 Arke 제거**로 제거할 수 있습니다.
- **설치 프로그램**, `arke-<version>-setup.exe`: 관리자 승인 없이 내 계정용으로, 또는 Program Files에
  모든 사용자용으로 설치하며, 시작 메뉴와 설정 › 앱에 추가됩니다. 제거는
  그곳에서 할 수 있습니다.

ARM64 PC에서는 `-arm64` 파일(`arke-<version>-arm64.exe`,
`arke-<version>-arm64-setup.exe`)을 사용하세요.

[Scoop](https://scoop.sh)을 사용하는 경우:

```bash
scoop bucket add arke https://github.com/Koimsurai/scoop-bucket
scoop install arke/arke
```

이후에는 Scoop이 최신 상태로 유지하며(`scoop update arke`), Arke는 업데이트를 Scoop에 맡깁니다.

빌드는 아직 코드 서명이 되어 있지 않으므로 처음에는 SmartScreen이 확인을 요청할 수 있습니다. SignPath Foundation을
통한 서명을 준비 중입니다. [코드 서명 정책](#코드-서명-정책)을 참조하세요.

Arke는 약 1시간마다 GitHub에서 새 버전을 확인하며, 사용자가 지시할 때만 설치합니다
(설정 › 정보). 업데이트에는 서명이 있으며, Arke는 자체 키로 서명된 파일만 설치합니다. GitHub이
느린 환경에서는 그곳에서 다운로드 경로를 지정할 수 있습니다([개인정보 보호](#개인정보-보호) 참조).

<details>
<summary><b>선택 사항: 백그라운드 서비스</b></summary>

설정 › 검색 › 실시간 업데이트에서 관리자 승인을 거쳐 작은 Windows 서비스를 설치합니다.
파일 시스템의 변경 저널과 마스터 파일 테이블만 읽으며, 파일 내용은 읽지 않고
다른 사용자의 프로필 폴더 안의 이름도 보고하지 않습니다. 같은 곳에서 제거할 수 있습니다.

</details>

## 검색 구문

검색 상자(Ctrl+F)에 입력합니다. 그 아래 패널에서 범위(이 폴더, 하위 폴더, 컴퓨터 전체)와
필터를 고르며, Tab 키로 이동할 수 있습니다. 이 폴더는 유사 일치로 필터링하므로 `rprt`로 `report`를 찾을 수 있습니다.
하위 폴더와 컴퓨터 전체에서는 입력한 그대로의 글자를 포함하는 이름을 표시합니다. 글자가 순서대로 들어 있기만 한 이름은 '비슷한 결과'
아래에 모이며 열어야 표시됩니다. 입력한 그대로 일치하는 것이 없으면 바로 표시됩니다. `'`로 시작하면(`'report`)
정확히 일치하는 것만 찾습니다. 필터는 직접 입력하여 조합할 수도 있습니다.

| 필터 | 예 | 의미 |
| --- | --- | --- |
| `type:` | `type:image;video`, `type:folder` | 파일 종류: folder, document, image, audio, video, archive, code, app |
| `ext:` 또는 `*.` | `ext:pdf;docx`, `*.png` | 파일 확장명 |
| `size:` | `size:>10mb`, `size:1mb..10mb`, `size:large` | 파일 크기(Everything과 같은 `empty`, `tiny`, `small`, `medium`, `large`, `huge`, `gigantic`) |
| `dm:` | `dm:today`, `dm:7d`, `dm:2026-11`, `dm:>2026-01-01` | 수정한 날짜: 키워드, 최근 N시간/일/주, 또는 날짜 범위 |
| `file:` / `folder:` | `folder: photos` | 파일만 또는 폴더만 |
| `folder\name` | `docs\report` | 이름이 `docs`와 일치하는 폴더 안의 이름 |
| `content:` | `content:"due date"` | PDF 및 Office 문서를 포함한 파일 안의 텍스트(이 폴더와 하위 폴더) |

이름 없이 필터만(`ext:pdf dm:7d`) 지정하면 결과가 최신순으로 표시됩니다. 날짜 키워드는
인터페이스 언어로도 쓸 수 있습니다(오늘, 이번주…). 컴퓨터 전체 검색에서는 자주 여는 항목일수록 위에 표시됩니다.
끄거나 지우려면 설정 › 검색을 여세요.

## 키보드

<details>
<summary>바로 가기 키</summary>

| 키 | 동작 |
| --- | --- |
| Ctrl+T | 폴더로 이동(최근 위치, 열려 있는 탭, 경로) |
| Ctrl+Shift+P | 명령 팔레트: 명령을 검색하여 실행. 모든 바로 가기 키는 설정 › 키보드 바로 가기에서 변경 가능 |
| Ctrl+N | 현재 폴더에서 새 창 열기 |
| Ctrl+W · Ctrl+Shift+T | 탭 닫기(분할 보기에서는 활성 쪽) · 닫은 탭 다시 열기 |
| Ctrl+Tab · Ctrl+Shift+Tab · Ctrl+1…9 | 탭 전환 |
| Ctrl+Shift+S · Ctrl+Shift+D | 이중 창: 동기화된 탐색 · 폴더 비교 |
| Alt+C · Alt+M | 분할 보기: 선택 항목을 다른 창으로 복사 · 이동 |
| Ctrl+F · Ctrl+Shift+F · Ctrl+K | 이 폴더 검색 · 이 폴더와 하위 폴더 검색 · 컴퓨터 전체 검색. Tab으로 범위와 필터로 이동 |
| Ctrl+L · Alt+D | 경로 편집 |
| F6 · Shift+F6 | 다음 · 이전 영역: 파일 목록, 사이드바, 경로 표시줄, 도구 모음, 검색 상자 |
| Tab · Shift+Tab | 다음 · 이전 정지 위치: 각 파일 목록(다른 창 포함), 사이드바, 경로 표시줄, 각 도구 모음 단추, 검색 상자 |
| Alt+← · Alt+→ · Alt+↑ | 뒤로 · 앞으로 · 위로 |
| F5 · Ctrl+R | 새로 고침 |
| Space | 빠른 미리 보기 |
| F2 | 이름 바꾸기(여러 개를 선택했으면 모두 바꾸기) |
| Shift+F10 | 바로 가기 메뉴 |
| Ctrl+Shift+N | 새 폴더 |
| Ctrl+C · Ctrl+X · Ctrl+V | 복사 · 잘라내기 · 붙여넣기(파일 탐색기와 공유) |
| Ctrl+Shift+C | 경로 복사 |
| Ctrl+Z · Ctrl+Y 또는 Ctrl+Shift+Z | 마지막 파일 작업 실행 취소 · 다시 실행 |
| Ctrl+Shift+A | 임시 보관함에 추가 |
| Delete · Shift+Delete | 휴지통으로 이동 · 영구 삭제 |
| Ctrl+H | 숨김 항목 표시 |
| Ctrl+Shift+1…4 · Ctrl+Shift+6 | 아이콘(아주 큰 아이콘부터 작은 아이콘) · 자세히 보기 |
| Ctrl+, | 설정 |

</details>

## 접근성

Arke는 Narrator와 NVDA가 사용하는 인터페이스인 UI Automation을 통해 Windows 화면 읽기 프로그램을
지원합니다. JAWS에서도 작동할 것입니다. NVDA와 UI Automation 도구로 확인했습니다. 화면 읽기 프로그램을
매일 사용하는 분들의 피드백을 다른 화면 읽기 프로그램에 대해서도 환영합니다.

키보드와 화면 읽기 프로그램으로 사용할 수 있는 부분: 파일 목록, 사이드바, 탭, 경로 표시줄, 도구 모음, 검색,
설정, 메뉴, 속성 창. F6과 Shift+F6으로 영역 사이를 이동합니다. 일부 대화 상자는 아직 확인하지 않았습니다.

[키보드 가이드](docs/keyboard.md)(영어)에 모든 바로 가기 키가 영역별로 정리되어 있습니다.
접근할 수 없거나 읽어 주지 않는 부분이 있으면 [issue를 만들어](https://github.com/Koimsurai/Arke/issues)
사용 중인 화면 읽기 프로그램과 그 버전을 적어 주세요.

## FAQ

<details>
<summary><b>집이나 직장에서 그냥 사용하기만 해도 AGPL이 영향을 주나요?</b></summary>

아니요. 라이선스가 의무를 부과하는 것은 수정한 Arke를 배포하는 경우(또는 네트워크를 통해
제공하는 경우)뿐입니다. 회사 안에서를 포함하여 사용하기만 한다면 의무는 없습니다.

</details>

<details>
<summary><b>시스템에서 무엇이 바뀌나요?</b></summary>

요청하지 않는 한 아무것도 바뀌지 않습니다. 선택 사항인 검색 서비스를 설치하면(사용자 승인 하에)
Windows에 등록되며, 서비스는
`HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\ArkeIndex`에 저장됩니다. 그 밖에 레지스트리를
변경하는 것은 선택 사항인 'Arke에서 폴더 열기' 설정뿐입니다. 이 설정은 Arke를 Windows 계정의
폴더 처리기로 등록하며, 쓰는 위치는 `HKEY_CURRENT_USER\Software\Classes` 아래뿐이고,
구체적으로는 `Folder`의 `open` 및 `explore` 동사입니다(셸이 여는 모든 폴더, 브라우저와 편집기의
'폴더에서 보기'를 포함하여 파일 탐색기 대신 Arke가 시작됩니다. 제어판처럼 Arke에서
표시할 수 없는 것은 그대로 파일 탐색기에 넘겨집니다). 'Win+E와 파일 탐색기 아이콘으로도 Arke 열기'를
켠 경우에 한해 Win+E 처리기도 등록됩니다. 이전 값은
`%APPDATA%\Arke\folder-handler-backup.json`에 저장되며, 설정을 끄거나 `arke --restore-explorer`를
실행하면 그대로 복원됩니다. 관리자 권한으로 실행되는 프로그램(예를 들어 작업 관리자의
'파일 위치 열기')은 사용자별 등록을 읽지 않으므로, 이 설정을 켜면 Arke의 폴더 열기 COM 클래스를
`HKEY_LOCAL_MACHINE\Software\Classes` 아래에 등록하기 위한 관리자 승인도 한 번 요청합니다
(`CLSID` 및 `AppID` `{8F3B6C21-4E7A-4D2B-9C5E-A1D04F7E3340}`,
'로그인한 사용자로 실행'이므로 Arke는 관리자 권한으로 실행되지 않습니다). 모든 사용자용 설치 프로그램은
이것을 직접 기록합니다. 거부하면 그 프로그램들만 계속 파일 탐색기를 사용하며, 설정을 끄거나
Arke를 제거할 때 이것을 다시 제거할지 묻습니다. 등록으로는 닿지 않는 경우, 예를 들어
`explorer.exe /select,...`를 위해 Arke는 새 파일 탐색기 창도 계속 감시합니다. Windows가
Win+E를 등록을 참조하지 않고 곧바로 파일 탐색기로 보내는 PC(Windows가 2026년 후반부터 순차적으로
적용하고 있는 변경)에서는 Arke가 백그라운드에서 실행되는 동안 키보드 후크로 Win+E를 받습니다.
이 후크는 Windows 키가 눌린 동안의 E에만 반응하며 아무것도 기록하지 않습니다. 설정은 `%APPDATA%\Arke`에,
검색 인덱스, 로그, 다운로드한 업데이트는 `%LOCALAPPDATA%\Arke`에 저장됩니다. 'Windows에 로그인할 때 시작'은
시작 프로그램 폴더의 바로 가기이고, '시작 메뉴에 Arke 표시'는 시작 메뉴 폴더의 바로 가기입니다. SFTP 및 WebDAV 위치의
암호는 Windows 자격 증명 관리자에 저장되며, '기억'을 선택했을 때만 저장됩니다. 선택 사항인 검색 서비스와
위의 관리자 권한 프로그램용 클래스만 관리자 승인이 필요합니다. 설치 프로그램을 사용하면
Windows가 설정 › 앱에 표시하는 제거 항목이 추가되며(내 계정용, 또는 모든 사용자용으로 설치한 경우 그 용도로),
승인을 요청하는 것은 모든 사용자용 설치의 경우뿐입니다.

</details>

<details>
<summary><b>완전히 제거하려면 어떻게 하나요?</b></summary>

설정 › 정보 › **이 PC에서 Arke 제거**. 설치했다면 검색 서비스(이 부분은 Windows가
관리자 승인을 요청합니다), 시작 메뉴와 'Windows에 로그인할 때 시작' 바로 가기, 저장된
SFTP 및 WebDAV 암호, 점프 목록, `%LOCALAPPDATA%\Arke`, `%APPDATA%\Arke`('내 설정 유지'를
선택하지 않은 경우), 마지막으로 exe 자체를 제거하고 제거한 내용을 표시합니다.

터미널이나 스크립트에서는 `arke --uninstall`을 사용합니다. `--keep-settings`, `--quiet`(대화 상자 없음.
서비스용 관리자 확인만), `--dry-run`(제거 대상만 나열)을 붙일 수 있습니다.
Scoop이나 winget(Arke가 winget으로 제공되는 경우)으로 설치했다면 `arke --uninstall`은
exe를 패키지 관리자에 맡기므로 `scoop uninstall arke` 또는 `winget uninstall Koimsurai.Arke`로 제거하세요.

'Arke에서 폴더 열기'도 꺼지고 이전 폴더 처리기가 복원됩니다. 직접 Arke를 제거하는 경우에는
폴더가 계속 파일 탐색기에서 열리도록 exe를 삭제하기 **전에** 그 설정을 끄세요(또는
`arke --restore-explorer`를 실행하세요).

</details>

<details>
<summary><b>SmartScreen이나 바이러스 백신이 경고하는 이유는 무엇인가요?</b></summary>

빌드가 아직 코드 서명되어 있지 않으며, 서명 없는 새 exe는 SmartScreen에서 평판이 없기 때문입니다. 각 릴리스의
노트에는 SHA-256 체크섬과 exe의 VirusTotal 검사 결과가 있으며, 언제든 소스에서 직접 빌드할
수 있습니다. 0.1.0 이후 릴리스에서는
`gh attestation verify arke-<version>.exe -R Koimsurai/Arke`로 exe가 이 저장소의 릴리스 워크플로로
빌드되었는지 확인할 수 있습니다.

일부 바이러스 백신 소프트웨어는 허용할 때까지 새 버전마다 차단합니다. 업데이트 후 Arke를 다시 시작할 때
새 버전이 차단되면 Arke는 원래 버전으로 되돌리고 그 사실을 알려 줍니다. 바이러스 백신에서
`arke.exe`를 허용한 다음 다시 업데이트하세요.

</details>

<details>
<summary><b>Linux 버전이나 macOS 버전도 나오나요?</b></summary>

아직은 계획이 없습니다. `crates/core`는 대부분 플랫폼에 의존하지 않지만, Arke를 Windows에서 빠르게
만드는 부분(MFT 인덱스, 셸 통합)은 Windows 전용입니다. 필요한 것을 issue로 알려 주세요.

</details>

## Arke가 하지 않는 것

여러 번 들어오는 요청 중에는 답이 이미 정해진 것이 있습니다. 여기서는 Arke가 하지 않는 것, 그 이유,
대신 쓸 수 있는 것을 정리했습니다. issue를 열고 같은 답변을 기다릴 필요가 없도록 하기 위해서입니다. 이를 요청하는
issue는 이 항목의 링크를 붙여 닫습니다.

### Arke 안에서 실행되는 플러그인이나 확장 기능

Arke는 하루에 수백 번 여는 프로그램을 대체하는 것입니다. 그 안의 코드가 오작동하거나 멈추거나
충돌하면 고장 난 것처럼 느껴지는 것은 Arke이며, 누구의 코드가 원인인지 알 수 없습니다. 플러그인 API는
수년간 호환성도 유지해야 하며, 개발자가 한 명뿐이면 Arke 자체 코드를 바꿀 때마다 발목을 잡습니다.
그래서 Windows 자체가 불러오는 바로 가기 메뉴 확장 기능조차 별도의 프로세스에서 실행하며 Arke 안에서는
실행하지 않습니다. 샌드박스를 써도 이는 달라지지 않습니다. 플러그인의 명령, 패널, 설정은 결국 Arke의 메뉴,
사이드바, 파일 작업 안에 있기 때문입니다.

**대신:** 다른 프로그램은 [연동 API](docs/integration.md)를 통해 바깥에서 Arke와 연동합니다
(Arke가 표시하는 내용 읽기, 폴더 열기, 명령 실행). 런처와 스크립트가 Everything과
연동하는 방식과 같습니다. 앞으로 추가할 예정인 것: Arke 인덱스의 읽기 전용 검색, 폴더나 선택 항목이
바뀔 때의 알림, 바로 가기 메뉴나 도구 모음에서 선택한 파일에 원하는 프로그램을 실행하는 사용자 지정
명령. 1.0 즈음에는 이를 활용한 커뮤니티 도구를 모아 두는 곳도 마련할 계획입니다.

### 다른 프로그램에 코드를 넣는 것

Arke는 다른 프로세스에 코드를 주입하지 않으며 Windows 자체 구성 요소도 대체하지 않습니다. 따라서 다른 앱의
열기 및 저장 대화 상자도 대체하지 않습니다. 이 대화 상자는 각 앱 안에서 실행되며, Windows에는 이를
다른 프로그램으로 바꾸는 공식적인 방법이 없습니다. 그렇게 하는 도구는 모두 시스템 DLL 대신 자체
DLL을 등록하며, 보안 소프트웨어는 이를 탈취로 취급합니다.

### 스스로 관리자 권한으로 실행하는 것

Arke는 스스로 권한을 상승시키지 않습니다. 일반 권한으로 실행되며, 무언가가 관리자 권한으로 시작하더라도
일반 권한으로 다시 시작합니다. 관리자 권한으로 실행되는 프로그램과 그것이 불러오는 모든 셸 확장은 PC의 무엇이든
바꿀 수 있는데, 파일 관리자는 하루 종일 열려 있습니다. 작업에 관리자 권한이 필요할 때(Program Files에 붙여넣는 경우 등)에는 Arke는 그 작업만
Windows에 요청하며(UAC), 그 작업은 Arke 밖에서 실행됩니다.

### 특정 프로그램만을 위한 특별 대응

Arke에는 특정 앱, 런처, 동기화 클라이언트만을 위해 작성한 코드가 없습니다. 모든 도구에 같은
연동 API와 같은 Windows 메커니즘을 제공하므로, 어떤 도구의 업데이트로 Arke가 깨지는 일이 없으며 모든 도구가
똑같이 취급됩니다.

### 요청하지 않은 네트워크 연결

Arke가 연결하는 곳은 사용자가 추가한 위치(네트워크 공유, SFTP, WebDAV)와 업데이트를 확인하기 위한 GitHub
뿐이며, 업데이트 확인은 끌 수 있습니다([개인정보 보호](#개인정보-보호) 참조). 다운로드는 서명으로 검증합니다.
원격 분석은 없으며, 제3자 서비스에 데이터를 보내는 기능은 사용자가 켜기 전까지 꺼져 있습니다.

### 웹 브라우저

브라우저는 내장하지 않습니다. 주소 표시줄에서 웹 페이지를 열지 않으며, 페이지를 실행하는 HTML 미리 보기도 없습니다.
브라우저 엔진은 Arke의 모든 창에 상당한 크기, 메모리, 공격 표면을 더하게 됩니다.

### 취향마다의 설정

설정을 추가하는 것은 사람마다 사용 방식이 뚜렷이 갈리고 다른 방법이 없을 때입니다. 세부 사항을 모두 옵션으로
만들기 위해서가 아닙니다. 인터페이스와 디자인 제안을 어떻게 판단하는지는
[About UI and design suggestions](https://github.com/Koimsurai/Arke/discussions/620)에 적어 두었습니다.

### Arke를 느리게 하는 것

속도는 Arke가 존재하는 이유입니다. 폴더를 열 때마다, 마우스 오른쪽 단추를 누를 때마다, 시작할 때마다 시간이 드는 기능은 설정
깊숙이 두더라도 넣지 않습니다. 기다릴 수 있는 작업은 백그라운드에서 실행합니다.

### 끌어오기 요청(지금은)

Arke는 아직 끌어오기 요청(pull request)을 받지 않습니다([CONTRIBUTING](CONTRIBUTING.md) 참조). 1.0 즈음에
받기 시작할 계획입니다. 그때까지는 문제를 설명한 issue나 코드의 어디에서 원인을 찾았는지 적은 issue가
더 도움이 됩니다.

## 문제 보고

가장 쉬운 방법은 Arke 안에서 보고하는 것입니다: **설정 › 정보 › 문제 보고 › GitHub에서 issue 열기**.
Arke와 Windows 버전, 주요 설정, 최신 로그 줄이 채워지며, 계정 이름, 컴퓨터 이름, 서버 이름,
파일 이름은 제거됩니다. 보고서를 복사하거나 파일로 저장하여 다른 방법으로 보낼 수도 있으며,
**로그 파일 표시**로 로그 자체를 열 수 있습니다.

Arke가 시작되지 않으면 로그는 `%LOCALAPPDATA%\Arke\arke.log`에 있습니다.

## 소스에서 빌드

Windows 10 또는 11, MSVC 빌드 도구, rustup이 필요합니다. 툴체인 버전은
`rust-toolchain.toml`에 고정되어 있으며 자동으로 설치됩니다.

```bash
cargo arke                     # run
cargo arke -- "C:\Windows"     # open a folder
cargo nextest run --workspace  # tests
cargo lint                     # clippy, as strict as CI
```

| 경로 | |
| --- | --- |
| `crates/core` | 플랫폼에 독립적인 모델: 목록 표시, 정렬, 필터, 검색, 인덱스 |
| `crates/formats` | 미리 보기와 내용 검색을 위한 파일 형식: Office, Markdown, EXIF, 텍스트 인코딩, 구문 강조 |
| `crates/app` | GPUI 앱과 그것이 필요로 하는 Windows 코드 |
| `crates/platform` | 앱에 의존하지 않는 운영 체제 계층: 파일 작업, 셸 메뉴, 드라이브, 휴지통(지금은 Windows만) |
| `crates/ui` | 디자인 시스템과 GPUI 컨트롤: 테마, 아이콘, 모션, 텍스트 입력, 팝업 |
| `crates/indexd` | 선택 사항인 백그라운드 서비스(MFT 및 USN 저널) |
| `crates/notes` | 릴리스 노트: changeset 형식과 변경 내역(새로운 기능 페이지와 xtask) |
| `tools/xtask` | 릴리스 도구: changeset, 버전 관리, 패키징, 게시 |

Arke는 현재 끌어오기 요청을 받지 않지만, 버그 보고와 아이디어는
[issue](https://github.com/Koimsurai/Arke/issues)로 언제든 환영합니다. 규칙과 릴리스 절차는
[CONTRIBUTING.md](CONTRIBUTING.md)를 참조하세요.

## 감사의 말

Arke는 Zed 편집기의 UI 프레임워크인 [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui)
와 [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)에 나열한 오픈 소스 크레이트 위에 만들어졌습니다.
검색 구문은 [Everything](https://www.voidtools.com/)을 따랐고, 모양은 [Files](https://files.community/) 앱에서
많이 배웠으며, 탭 사이드바는 Arc 브라우저에 대한 오마주입니다.

[LINUX DO](https://linux.do) 커뮤니티에 감사드립니다.

이름은 그리스 신화에서 유래했습니다. 아르케는 이리스의 쌍둥이 자매이며, 둘 다 날개 달린 전령입니다.

## 코드 서명 정책

Free code signing provided by [SignPath.io](https://about.signpath.io/), certificate by
[SignPath Foundation](https://signpath.org/)(SignPath.io에서 무료로 제공하는 코드 서명, 인증서는
SignPath Foundation에서 발급).

- 커밋 및 검토: [Koimsurai](https://github.com/Koimsurai)
- 승인: [Koimsurai](https://github.com/Koimsurai)

서명되는 것은 이 저장소의 GitHub Actions 릴리스 워크플로가 태그가 붙은 커밋에서 빌드한 exe
뿐이며, 각 릴리스는 서명 전에 수동으로 승인됩니다.

## 개인정보 보호

Arke는 사용자나 사용자의 파일에 관한 어떤 데이터도 수집하거나 전송하지 않습니다. 온라인에 연결하는 것은
GitHub에서 새 버전을 확인할 때(약 1시간마다, 설정 › 정보에서 끌 수 있음),
설치를 선택했을 때 다운로드할 때, 그리고 사용자가 직접 여는 네트워크 공유, SFTP, WebDAV 위치에
연결할 때뿐입니다.

사용하는 지역에서 GitHub이 느리거나 차단되는 경우 설정 › 정보 › 업데이트 ›
다운로드 경로에 직접 고른 미러(GitHub 주소 앞에 붙이는 `https://` 주소)나
HTTP 프록시(`host:port`)를 입력하면 업데이트 확인과 다운로드가 그곳을 거칩니다. Arke에는
자체 경로가 내장되어 있지 않으며 입력한 경우에만 사용합니다. 경로 운영자는 사용자의 IP 주소와 확인하거나
다운로드한 Arke 버전을 알 수 있습니다. 그 밖의 것은 거치지 않습니다. 경로에 연결할 수 없으면
GitHub에 직접 연결하고 그 사실을 설정 아래에 표시합니다. Arke는 자체 키로 서명된 파일만
설치하므로 미러나 프록시가 변조된 버전이나 이전 버전으로 바꿔치기할 수 없습니다.

## 라이선스

[AGPL-3.0](LICENSE). 서드파티 고지는 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)에, exe에 포함된
의존성의 라이선스 전문은 [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)(설정 › 정보 › 라이선스에서도
볼 수 있음)에 있습니다.
