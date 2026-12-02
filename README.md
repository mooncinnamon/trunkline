# Trunkline

trunk / branches / tags 구조의 Subversion 저장소를 SourceTree처럼 다루는 macOS 데스크톱 앱입니다 (Tauri 2 + React + TypeScript).

## 기능
- 워킹카피 상태 보기, 커밋, 추가·되돌리기·삭제·이름 바꾸기, changelist, ignore
- 히스토리(대형 저장소에서도 빠른 목록과 검색), blame, 나란히·통합 diff
- 브랜치·태그 만들기, 전환, 병합(병합 안 된 리비전 미리 보기), 삭제
- 텍스트·속성·트리 충돌 해결 (이름 바뀐 파일 자동 추적 포함)
- 서버 로그인과 인증서 확인, 비밀번호는 svn이 macOS 키체인에 저장

## 설치
1. Subversion 명령어가 필요합니다 (1.10 이상).
   ```bash
   brew install subversion
   ```
2. [Releases](../../releases)에서 최신 `.dmg`를 내려받아 `Trunkline.app`을 응용 프로그램 폴더로 옮깁니다.
3. 아직 Apple 개발자 서명이 없어서 처음 열 때 macOS가 막습니다. 아래 중 하나로 한 번만 허용하면 됩니다.
   - 앱을 연 뒤 **시스템 설정 → 개인정보 보호 및 보안**에서 **그래도 열기**를 누릅니다.
   - 또는 터미널에서:
     ```bash
     xattr -dr com.apple.quarantine /Applications/Trunkline.app
     ```

### 업데이트
v0.1.1부터는 새 버전이 나오면 앱 위쪽에 알림이 뜨고, **설치 → 다시 시작**으로 업데이트됩니다. 앱 메뉴 **업데이트 확인…**으로 직접 확인할 수도 있고, 설정에서 자동 확인을 끌 수 있습니다. v0.1.0을 쓰고 있다면 한 번만 Releases에서 새 버전을 직접 받아 설치하세요.

특정 워킹카피로 바로 열기:
```bash
open -a Trunkline --args <워킹카피 경로>
```

## 라이선스
[MIT](LICENSE)

## 개발

### 준비물
- Node.js, npm
- Docker (로컬 테스트 서버용, 예: Rancher Desktop)
- Rust (`brew install rustup` → `rustup default stable`)
  - Tauri 크레이트와 npm 패키지(`@tauri-apps/api`, `@tauri-apps/cli`)는 같은 minor 버전이어야 빌드됨. 현재 2.12 고정 (플러그인 기반 크레이트 `tauri-plugin`이 아직 2.13을 지원하지 않음)
  - Homebrew의 rustup은 keg-only라서 PATH에 직접 추가해야 함: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`
- Subversion 1.10 이상 (`brew install subversion`, 테스트에는 `svnadmin`도 필요)

### 명령
| 목적 | 명령 |
|---|---|
| 의존성 설치 | `npm install` |
| 개발 실행 | `npm run tauri dev` |
| Rust 테스트 (+ TS 바인딩 재생성) | `cargo test --workspace` |
| Docker 서버 테스트 포함 | `cargo test --workspace -- --include-ignored` (서버를 먼저 띄울 것) |
| TS 바인딩만 재생성 | `npm run bindings` (커맨드나 타입을 바꾼 뒤) |
| 타입 검사 | `npx tsc --noEmit` |
| 디버그 .app 빌드 | `npm run tauri build -- --debug --bundles app` |
| 특정 워킹카피로 실행 | `open -a "target/debug/bundle/macos/Trunkline.app" --args <워킹카피 경로>` |

### 로컬 테스트용 SVN 서버 (Docker)
`dev/docker-compose.yml`로 같은 저장소를 두 방식으로 제공합니다. 첫 실행 때 `demo` 저장소(trunk/branches/tags)를 만듭니다.

- `svn://localhost/demo` — svnserve
- `https://127.0.0.1:8443/svn/demo` — Apache + mod_dav_svn, 자체 서명 인증서 (인증서 확인 흐름 테스트용)
  - `localhost`가 아니라 `127.0.0.1`을 쓰세요. svn의 https 클라이언트는 IPv6(::1)를 먼저 시도하고 IPv4로 넘어가지 않는데, Rancher Desktop은 IPv6 루프백을 전달하지 않습니다
  - 인증서 실패 사유는 "발급 기관 신뢰 불가 + 호스트 이름 불일치" 두 가지로 나옵니다

```bash
docker compose -f dev/docker-compose.yml up -d --build
echo -n dev | svn checkout --username dev --password-from-stdin svn://localhost/demo/trunk ~/svn-demo
```

- 포트는 127.0.0.1에만 바인딩 (3690, 8443)
- 테스트 계정: `dev` / `dev` (읽기·쓰기), `reviewer` / `reviewer` (읽기 전용). 익명 접근은 거부
- 앱은 로그인이 필요하면 로그인 창을 띄웁니다. "비밀번호 저장"을 켜면 svn이 macOS 키체인에 저장합니다
- 저장된 테스트 계정 지우기: `svn auth --remove svn://localhost:3690` (https는 `svn auth --remove https://127.0.0.1:8443`)
- 신뢰한 테스트 인증서 지우기: `svn auth --remove "https://127.0.0.1:8443"` 또는 `~/.subversion/auth/svn.ssl.server/`의 해당 파일 삭제
- 서버 데이터 초기화: `docker compose -f dev/docker-compose.yml down -v`

#### 대형 저장소 (History 성능 확인용)
리비전 1만 개짜리 `big` 저장소를 만듭니다. 500번째 커밋마다 한글 메시지("릴리스 준비 #n")가 들어 있어 검색 확인에 씁니다. 서버 테스트는 이 저장소 없이도 돕니다.

```bash
python3 dev/svn-server/make-big-repo.py 10000 \
  | docker exec -i svn-client-dev-svn sh -c 'svnadmin create /srv/svn/big && svnadmin load -q /srv/svn/big'
docker restart svn-client-dev-svn
echo -n dev | svn checkout --username dev --password-from-stdin svn://localhost/big/trunk ~/svn-big
```

### 릴리스
1. `package.json`, `Cargo.toml`, `src-tauri/tauri.conf.json`의 `version`을 올리고 커밋합니다.
2. 같은 버전의 태그(`v0.1.1` 등)를 push하면 `.github/workflows/release.yml`이 universal `.dmg`, 업데이트 번들(`.app.tar.gz` + `.sig`), `latest.json`을 초안 릴리스로 올립니다. 태그와 앱 버전이 다르면 빌드가 멈춥니다.
3. 초안을 확인하고 게시하면, 설치된 앱들이 `releases/latest/download/latest.json`을 보고 업데이트합니다.

업데이트 번들은 Tauri 서명 키로 서명합니다. 개인 키는 저장소 Secrets(`TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`)에만 두고, 공개 키는 `tauri.conf.json`의 `plugins.updater.pubkey`에 있습니다. 개인 키를 잃어버리면 이미 설치된 앱은 더 이상 자동 업데이트를 받을 수 없으니 따로 백업해 두세요.

### 구조
- `crates/svn-core` — svn CLI 래퍼 (Tauri 의존성 없음, `cargo test`로 단독 검증)
- `src-tauri` — Tauri 앱. 프런트가 호출하는 커맨드는 `src/commands/`
- `src` — React 프런트엔드. `src/lib/bindings.ts`는 tauri-specta가 자동 생성하므로 직접 수정하지 말 것
