# MightyTrade

국내·미국 주식의 시세, 기업 공시, 뉴스, 계좌와 주문을 한 화면에서 이어 보는 웹 서비스입니다. 퀀트 랩에서는 과거 자료로 전략을 실험하고, 거래 도구에서는 예상 손익과 주가 변동에 따른 계좌 영향을 계산할 수 있습니다.

- 기본 API는 `server-rs/`의 Rust 서버입니다. Axum과 Tokio를 쓰며 SQLite 또는 JSON에 저장합니다.
- 웹은 `client/`의 React, Vite, TypeScript로 만들었습니다.
- `server/`의 Python Flask API는 이전 동작을 확인하는 참고용입니다. 새 마켓 데스크와 주문 검증 기능은 Rust 서버를 기준으로 합니다.
- `deploy/`에는 Oracle Cloud VM용 nginx와 systemd 설정이 있습니다.

## 실거래 현황 보기

로그인 후 상단 **실거래 현황**(`/positions`) 또는 휴대폰 하단 **실거래**를 여세요. 계좌와 자동매매 화면에서도 바로 갈 수 있습니다. 현재 연결된 실전 계좌에서 수량이 남아 있는 국내·미국 종목을 20초마다 다시 조회합니다. 종목명을 누르면 차트로 이동합니다.

- **봇 보유만**을 누르면 실거래·반자동 봇도 보유한 종목만 남습니다. 수량과 수익률은 직접 매매한 주식까지 포함한 계좌 기준입니다. 봇 기록은 수량에 더하지 않습니다.
- **수익**이나 **손실**을 누르면 해당 종목만 볼 수 있습니다. 검색창에 종목명, 종목 코드, 봇 이름을 입력하거나 수익률 순서를 바꿔 보세요.
- 수익률은 매도 비용 차감 전 현재가를 평균단가와 비교합니다. 국내와 미국 합계는 통화별 총매입금액을 기준으로 계산합니다. 현재가나 평단을 확인할 수 없는 종목은 합계에서 제외하고 화면에 안내합니다.

## 마켓 데스크 사용하기

로그인 후 **마켓 데스크**(`/desk`)를 여세요. 어디서든 **⌘K** 또는 **Ctrl+K**로 종목명·코드·메뉴 이름을 검색할 수 있습니다. 예를 들어 `삼성전자 비교`, `AAPL 공시`, `US NVDA 차트`를 입력하고 결과에서 원하는 종목을 고릅니다. 화면이 좁으면 **내 종목**을 펼치면 됩니다. 이 화면에서 시세를 보거나 계산하고 가격 알림을 설정해도 주문은 전송되지 않습니다.

| 메뉴 | 할 수 있는 일 |
| --- | --- |
| 종목 요약 | 등락 지도에서 종목을 고르고 가격, 이동평균, 거래량, 기업 정보와 관련 기사를 봅니다. 차트의 노란 점을 누르거나 방향키와 Enter로 기사 날짜를 고릅니다. |
| 관심 뉴스 | 열면 최대 6종목의 기사와 실적 일정이 자동으로 나옵니다. **시장 뉴스**, **공시 모아보기**, 기사·공시 **전후 주가**도 확인할 수 있습니다. |
| 공시·재무 | 국내 OpenDART와 미국 SEC EDGAR에서 최근 1년 공시 최대 40건과 최근 3개 연도의 주요 재무 수치를 봅니다. 원문에서 정정 여부와 결산일을 확인하세요. |
| 조건 검색 | 같은 시장에서 최대 12종목을 골라 수익률, 이동평균, 거래량, 최대 낙폭으로 좁히고 결과를 CSV로 저장합니다. |
| 종목 비교 | 최대 5종목의 공통 거래일로 종가, 수익률, 낙폭과 변동성을 비교합니다. 상관계수와 베타는 일간 수익률 표본이 20개 이상일 때 계산합니다. |
| 계산·알림 | 수수료, 매도 세금, 체결 가격 차이와 손실 예산을 반영한 수량을 계산합니다. 시장별 관심 목록 앞 40종목에서 가격이 기준선을 통과하면 한 번 알립니다. |
| 금리·경제 | 미국 국채 만기별 금리와 장단기 차이, 미국 물가·고용 발표를 비교합니다. |

시세의 **기준 시각**과 앱의 **조회 시각**은 다를 수 있습니다. 거래소 현지 날짜에 일봉이 없으면 기사·공시 뒤 첫 일봉을 표시합니다. 이 비교만으로 가격 변동의 원인을 알 수 없습니다. 가격 알림은 이 브라우저에서 화면이 보이고 관심 목록의 시세가 갱신될 때만 동작합니다. 백그라운드 푸시나 자동 주문 기능은 없습니다.

자세한 사용법과 제공처별 자료 범위는 [마이티워크 사용 안내](https://mightywork.duckdns.org/projects/3b9607ded5c3439ea724ad6e08d5c09c/wiki/b10890ad62a5441ca04c20d402ec694a)를 참고하세요.

## 구조

```text
server-rs/src/
├── auth/, users/              로그인, OTP, 사용자 설정과 증권사 연결
├── market/                    시세, 일봉, 호가, 종목 뉴스
│   └── official/              DART, SEC, 미국 국채와 노동통계
├── integrations/, realtime/   토스·키움 어댑터와 실시간 이벤트
├── account/, trading/         잔고, 주문 확인, 한도, 전송 기록과 정정
├── quant/, autotrade/         전략 검증과 모의·실거래 봇
└── storage/                   SQLite와 JSON 저장소

client/src/
├── api/, context/, hooks/     요청, 계정별 시세, 화면 상태
├── components/desk/           등락 지도, 종목 비교, 조건 검색과 알림
├── components/research/       기업·공시·경제 정보
├── components/trading/        가격과 주문 확인, 주문 전송 내역
├── components/chart/          시세 차트와 기술적 지표
├── lib/, indicators/          계산과 단위 테스트
└── pages/                     마켓 데스크, 시세, 계좌, 퀀트 랩, 자동매매, 설정
```

<details>
<summary>이전 Python 서버의 파일 구조</summary>

```
server/app/
├── __init__.py          create_app(): 설정 로드, 스토리지 초기화, blueprint 등록
├── config.py            환경변수 기반 설정 (.env)
├── errors.py            ApiError → JSON 에러, NotImplementedError → 501
├── crypto.py            DB 저장 비밀값(OTP secret, 증권사 키) 암호화 (Fernet)
├── transport_crypto.py  클라→서버 비밀값 전송 암호화 (RSA-OAEP-256 + AES-256-GCM)
├── storage/             저장소 추상화
│   ├── base.py            Store 인터페이스 (get/put/delete/find)
│   ├── json_store.py      파일 DB 구현 (컬렉션당 JSON 파일, 파일락 + 원자적 쓰기)
│   └── sqlite_store.py    SQLite(WAL) 구현 + JSON→SQLite 마이그레이션 유틸리티
├── auth/                구글 로그인 + OTP (2단계 세션)
│   ├── google.py          Google ID 토큰 검증, 허용 이메일 체크
│   ├── otp.py             TOTP 등록/검증, 실패 횟수 잠금
│   ├── tokens.py          JWT httpOnly 쿠키 (pending / session)
│   ├── decorators.py      @login_required, @pending_required
│   └── routes.py          /api/auth/*
├── integrations/toss/   토스증권 API 클라이언트 (토큰 공유 캐시, 재발급, 429 재시도, 에러 매핑)
├── admin/               관리자: 가입 승인·거절, 계정 삭제(OTP 재확인, 데이터 전체 삭제)
├── account/             계좌: 보유종목·손익·매수가능금액, 조건주문(OCO 익절/손절, 기본 드라이런 + OTP)
├── realtime/            실시간 중계: 사용자별 토스 웹소켓 1개 → 브라우저 SSE (호가 5회/초로 합침)
├── users/               계정별 데이터 (관심종목, 설정, 증권사 API 키)
├── market/              시세/차트
│   ├── models.py          Market(KR/US), Interval, Candle, Quote
│   ├── registry.py        시장별 provider 선택 (MARKET_PROVIDER_KR/US)
│   ├── aggregate.py       1m→5m/15m/1h, 1d→1w 봉 집계
│   ├── providers/         mock / toss(시세·차트·검색 + US 영문명 배치 보강)
│   ├── extras.py          토스 전용: 지수, 장 운영 상태, 투자경고/VI, 투자자 수급, 호가 스냅샷
│   └── routes.py          /api/market/candles, /quote(s), /search, /overview, /warnings, /investor-flow, /orderbook
├── quant/               퀀트 연구 (백테스트 · 포트폴리오)
│   ├── indicators.py      지표 계산 (클라이언트 TS와 동일 결과, shared/fixtures로 검증)
│   ├── engine.py          백테스트 엔진: 종가 판단 → 다음 봉 체결, 시장가/지정가/스톱, 수수료·세금·슬리피지
│   ├── metrics.py         CAGR, MDD, 샤프/소르티노/칼마, 승률, 손익비 …
│   ├── optimize.py        파라미터 격자 탐색 (최소 매매 수, 주변 평균으로 안정성 평가)
│   ├── walkforward.py     워크포워드 검증 (롤링/누적, 검증 구간만 이어붙인 수익곡선, WFE)
│   ├── montecarlo.py      매매 부트스트랩/셔플 → 수익률·MDD 분포, 손실 확률
│   ├── portfolio.py       멀티자산 자산배분 6종(올웨더·60/40·1/N·리스크패리티·듀얼모멘텀·VAA) 리밸런싱 엔진
│   ├── worker.py          최적화·워크포워드·몬테카를로·포트폴리오용 spawn 프로세스 풀 (GIL 격리)
│   ├── strategies/        스윙 7종(이평·터틀·MACD·볼린저·RSI2·IBS·TSMOM) + 단타 4종(변동성돌파·갭회귀·ORB·VWAP)
│   └── routes.py          /api/quant/strategies, /defaults, /backtest, /optimize, /walkforward, /montecarlo, /portfolio/*
├── trading/             주문: 미리보기→OTP 잠금 해제(30분)→전송, 호가단위·상하한가·잔고 검증, 일일/건당 한도, 감사 기록
│   ├── orders.py          주문 검증·전송·조회·취소·정정, 잠금/한도
│   ├── ticks.py           KRX/US 호가 단위 반올림·포맷
│   └── routes.py          /api/trading/*
└── autotrade/           자동매매 봇: 스윙봇·단타봇(일봉/분봉)·리밸런싱 봇, 모의(기본)/실거래, 전체 중지
    ├── bots.py            단일·멀티자산 봇 설정·상태·이벤트 로그 저장
    ├── executor.py        스윙(일봉)·단타(5m/15m 분봉 + 장마감 청산) 모의/실거래 실행
    ├── rebalance.py       멀티자산 리밸런싱 봇(매도 우선 체결 → 매수) 모의/실거래 실행
    ├── scheduler.py       정규장 스케줄러 (파일 락으로 서버당 1개)
    └── routes.py          /api/autotrade/*

```

</details>

## 인증 흐름

1. Google 로그인 후 웹이 `POST /api/auth/google`로 ID 토큰을 보냅니다.
2. 서버가 토큰과 계정 승인 여부를 확인합니다. 승인된 계정에만 OTP 확인용 임시 쿠키를 발급합니다. 기본 유효 시간은 10분입니다.
3. 처음에는 `POST /api/auth/otp/setup`으로 받은 QR 코드를 인증 앱에 등록합니다. 다음 로그인부터는 바로 인증 코드를 입력합니다.
4. `POST /api/auth/otp/verify`로 인증에 성공하면 임시 쿠키를 지우고 세션 쿠키를 발급합니다. 로그인한 계정에 허용된 기능을 사용할 수 있습니다. 주문 전송에는 별도로 거래 잠금 해제가 필요합니다.

두 쿠키 모두 `HttpOnly`와 `SameSite=Strict`를 사용합니다. 개발 환경에서는 Vite 프록시, 운영 환경에서는 nginx를 통해 웹과 API를 같은 주소에서 제공합니다.

## 로컬 실행

Rust와 Cargo, Node.js와 npm이 필요합니다. Google OAuth 웹 클라이언트의 승인된 JavaScript 원본에 `http://localhost:5173`을 등록합니다.

```bash
# 저장소 루트에서 처음 한 번만 실행합니다. 기존 설정은 유지합니다.
cp -n server/.env.example server/.env
cp -n client/.env.example client/.env
(cd client && npm ci)
```

`server/.env`의 `GOOGLE_CLIENT_ID`와 `client/.env`의 `VITE_GOOGLE_CLIENT_ID`에 같은 웹 클라이언트 ID를 넣습니다. 서버에는 별도의 `SECRET_KEY`, `ENCRYPTION_KEY`와 관리자 이메일 목록 `ADMIN_EMAILS`를 설정합니다. 운영 계정·데이터와 분리해 확인하려면 빈 `DATA_DIR`, 두 시장의 `mock` 시세와 `AUTOTRADE_SCHEDULER=false`를 사용하세요.

모의 시세를 표시하는 주문창에서는 직접 주문을 막습니다. **시세 설정만으로 연결된 증권사 계좌와 자동매매가 모의투자로 전환되지는 않습니다.** 연습용 환경에는 실계좌를 연결하지 마세요.

```bash
./scripts/dev.sh
```

Rust API는 `127.0.0.1:5001`, 웹은 `http://localhost:5173`에서 열립니다. 개발 스크립트는 Rust를 빌드한 뒤 `server/`를 작업 디렉터리로 사용합니다. 이전 API는 Python 가상 환경을 준비한 뒤 `USE_PYTHON_API=1 ./scripts/dev.sh`로 실행할 수 있습니다.

## 검사와 버전

```bash
(cd server-rs && cargo test)
(cd client && npm test && npm run build)
(cd server && .venv/bin/pytest -q)
```

Python 환경을 처음 만들 때는 `(cd server && python3 -m venv .venv && .venv/bin/pip install -r requirements-dev.txt)`를 실행합니다. 외부망을 쓰는 미국 국채·노동통계 형식 검사는 선택 사항입니다.

```bash
(cd server-rs && cargo test --locked --lib market::official -- --ignored --nocapture)
```

버전을 올릴 때는 `./scripts/bump-version.sh minor`처럼 실행합니다. 루트 `VERSION`, 클라이언트와 서버의 패키지 버전 및 잠금 파일을 함께 갱신합니다. 변경 이력은 [CHANGELOG.md](CHANGELOG.md)에 기록하고 검증한 커밋에 `vX.Y.Z` 태그를 붙입니다.

## 시세와 공식 자료 연결

`MARKET_PROVIDER_KR`과 `MARKET_PROVIDER_US`는 시장별로 설정합니다. 기본값 `mock`이면 해당 시장의 차트와 기업 자료는 예시입니다. Rust에서 `broker`, `toss`, `kiwoom`을 쓰면 각 사용자가 설정에서 선택한 증권사로 시세를 요청합니다. 두 시장이 모두 모의일 때 금리·경제 자료도 예시입니다.

| Rust 서버의 선택 설정 | 용도 |
| --- | --- |
| `OPENDART_API_KEY` | 국내 공시와 재무제표를 위한 OpenDART 40자 인증키 |
| `SEC_USER_AGENT` | 미국 공시와 재무제표를 조회하는 운영 조직명과 연락 가능한 이메일 |

설정은 서버에서만 읽습니다. 값이 없으면 공시 화면에서 공식 사이트로 이동해 원문을 확인할 수 있습니다. 미 재무부와 미국 노동통계국의 공개 조회에는 별도 키가 필요 없습니다. 조회가 늦거나 실패한 항목은 화면에서 출처·시각과 상태를 확인하세요.

### 공개 뉴스와 무료 종목 진단

- **마켓 데스크 → 관심 뉴스**는 종목별 기사가 도착하는 대로 표시합니다. 관심종목이 없거나 종목 기사를 찾지 못하면 국내 또는 미국 시장 기사를 따로 보여 줍니다. **시세/차트 → 리서치**와 **종목 요약**도 기업 정보와 뉴스를 따로 불러옵니다.
- 창을 보는 동안 3분마다 갱신하고 연결이 끊기면 30초 뒤에 다시 시도합니다. 서버는 빈 응답을 15초 만에 다시 조회할 수 있습니다. 제공처 장애 때는 최대 1시간 전까지 받은 기사를 ‘이전 기사’로 표시합니다.
- 국내 종목은 네이버 금융, 미국 종목은 Yahoo Finance에서 조회합니다. 결과가 없으면 공개 RSS에서 찾습니다. 시장 뉴스는 Google 뉴스에서 조회하고, 필요하면 국내는 연합뉴스, 미국은 Yahoo Finance 지수 뉴스에서 가져옵니다. 구독 전용 표시와 일부 구독 매체를 걸러 냅니다. 네이버 일반 기사와 무료로 공개됐다고 명시된 원문만 연결합니다. 공개 여부를 알 수 없으면 제목과 발행 정보로 기사 전후 주가를 비교할 수 있습니다. 원문을 따로 수집하지 않습니다.
- 서버 실행 파일의 `--check-news` 옵션은 계정, 설정 파일, 저장소, 주문 기능을 열지 않고 삼성전자, 애플, 국내·미국 시장 공개 기사의 출처와 건수만 출력한 뒤 종료합니다. 배포 중 이 점검에서 누락이 있어도 API는 정상적으로 재시작합니다.
- **시세/차트 → 종목 진단**과 **자동매매 → 주문 전 무료 점검**은 마이티 트레이드 서버에서 계산합니다. 주가 흐름 30%, 재무 25%, 뉴스와 시장 상황 20%, 위험 관리 25%로 점수를 매깁니다. 점수는 수익 확률을 뜻하지 않습니다. 진단은 주문을 보내지 않습니다.
- 외부 AI 호출과 신규 키 등록을 제거했습니다. 이전에 등록한 키는 사용하지 않으며, 키가 있는 계정의 **설정 → 이전에 저장한 외부 AI 키**에서 직접 삭제할 수 있습니다. 여기서 삭제해도 외부 서비스의 계약이나 발급 상태는 바뀌지 않습니다.
- 기존 앱의 `POST /api/ai/committee/diagnose` 요청도 항상 자체 계산을 사용합니다. `/api/users/me/llm`은 본인의 이전 키 저장 여부 확인과 삭제만 지원합니다. 변경 사항을 적용하려면 서버와 웹을 함께 업데이트하세요.

## 증권사 API 키

사용자가 **설정**에서 자기 계정에 토스증권이나 키움증권을 연결합니다. 키움 모의 계좌와 실전 계좌를 구분하고 전환한 뒤에는 계좌와 주문 내역을 다시 확인하세요.

- 계좌 연결은 OTP를 다시 확인한 뒤 증권사에 연결해 검증합니다. 브라우저의 키 전송에는 WebCrypto와 HTTPS를 사용합니다. 로컬 개발은 localhost에서 실행하세요.
- 자격 증명은 서버의 `ENCRYPTION_KEY`로 암호화합니다. 키는 데이터베이스와 분리해 보관하고, 기존 데이터를 사용할 때 바꾸지 마세요. 키를 잃으면 저장된 OTP와 자격 증명을 복원하기 어렵습니다.
- 증권사에 등록한 허용 IP와 서버 공인 IP가 일치하는지 확인하세요. 같은 토스 키를 개발·운영 서버 양쪽에서 사용하면 토큰 갱신이 서로 영향을 줄 수 있습니다.
- 시세와 주문 정보는 계정별로 분리합니다. Rust 서버가 실시간 연결을 중계하며, 운영에서는 nginx의 `/api/realtime/` 경로에서 응답 버퍼링을 끕니다.

## 퀀트 랩 (백테스트)

기본 전략은 `server-rs/src/quant/strategies/`, 주문을 가정해 성과를 계산하는 코드는 `server-rs/src/quant/engine.rs`에 있습니다. 비용과 거래 시점을 지정하고 과거 구간과 이후 구간을 나눠 성과를 비교하세요. 과거 수익률이 향후 수익을 보장하지 않습니다. 연간 재무제표에 과거 수치를 수정한 보고서가 포함될 수 있어, 과거 판단 시점에 공개된 수치가 필요하면 당시 원문을 확인해야 합니다.

## 가입 승인 · 관리자

- 관리자 = `server/.env`의 `ADMIN_EMAILS`(쉼표 구분). DB가 아니라 환경 설정이라 데이터를 고쳐 관리자가 될 수 없음. 관리자는 자동 승인.
- 새 Google 로그인은 **승인 대기**로 등록되고, 승인 전에는 OTP 등록·모든 API가 막힘. 거절된 계정은 로그인 시 거절 안내.
- 관리자 메뉴(승인 대기 건수 배지): 승인 / 거절(승인 취소, 해당 봇 자동 정지) / 삭제.
- 삭제: 관리자 OTP + 이메일 입력 확인. 프로필·OTP, 관심종목·설정, 토스 키(캐시 토큰 포함), 봇·기록, 주문 기록을 삭제. 실거래 봇에 보유·미체결이 있으면 기본 거부. 자기 자신·다른 관리자는 삭제 불가.
- 이 기능 이전에 만들어진 계정은 승인된 것으로 간주.
- `ALLOWED_EMAILS`는 선택 사항(지정하면 그 이메일만 가입 신청 가능). 비우면 누구나 신청하고 관리자가 승인.

## 거래 · 자동매매

### 직접 주문과 전송 결과

1. 시세 화면에서 매수·매도, 주문 방식, 수량을 고르고 **주문 확인**을 누릅니다. 수량, 호가 단위에 맞춘 가격, 증권사 확인 시세, 통화와 거래 구분을 확인합니다. 미리보기는 2분간 유효합니다.
2. 전송은 OTP로 거래 잠금을 해제한 동안만 가능합니다. 서버는 사용자가 확인한 계좌와 주문 내용이 여전히 일치하는지 검사합니다. 시장가 주문이나 호가 잔량을 사용한 예상 체결 금액은 실제 체결과 달라질 수 있습니다.
3. **계좌 → 주문 전송 기록**에는 직접·자동으로 보낸 최근 100건의 신규·예약 주문이 나옵니다. 접수 확인은 증권사가 주문을 받은 단계입니다. 실제 체결 가격과 수량은 증권사 내역을 확인하세요.
4. **전송 중** 또는 **확인 필요**라면 새로 주문하기 전에 미체결·체결·예약 주문 내역을 확인하세요. 증권사 응답이 끊기거나 접수 번호가 없으면 당일 한도와 식별자를 유지합니다. 이 상태가 자동으로 체결 또는 거절로 바뀐다고 가정하지 마세요.
5. 지정가 정정에는 거래 잠금 해제가 필요합니다. 이미 체결된 수량은 정정에서 제외합니다. 취소 요청은 잠긴 상태에서도 보낼 수 있습니다. 정정·취소가 처리되는 동안에도 원주문이 거래될 수 있습니다.

토스의 익절·손절 동시 예약(OCO)은 조건 확인 후 별도 OTP가 필요합니다. 키움 연동은 증권사 예약 주문을 지원하지 않으며, 국내 주식 신규 주문은 숫자 6자리 종목으로 제한합니다.

### 주문 API 연동

- `POST /api/trading/orders`는 기본 미리보기입니다. 웹은 확인한 `preview_token`을 같은 조건에 포함해 `dry_run=false`로 전송합니다. 미체결 목록의 `edit_token`은 계좌와 주문 번호를 구분하며 정정·취소에서 사용합니다.
- 직접 API를 연동할 때 같은 주문 의도에는 같은 `client_order_id` 또는 `clientOrderId`를 사용합니다. 영문·숫자·하이픈·밑줄을 조합한 8~64자입니다. 미리보기 토큰과 고정 식별자를 모두 생략한 이전 방식의 요청은 매번 별도 주문으로 처리됩니다.
- 일반·단일 조건·OCO 신규 주문은 증권사 전송 전에 저장소에 기록을 남기고 당일 한도를 확보합니다. 설정은 `TRADING_UNLOCK_MIN`, `TRADING_MAX_ORDERS_PER_DAY`, `TRADING_MAX_ORDER_KRW`, `TRADING_MAX_ORDER_USD`입니다. 현재 사용자의 접수 결과는 `GET /api/trading/submissions`에서 조회합니다.

### 자동매매

퀀트 랩 또는 자동매매 메뉴에서 봇을 만들면 모의 모드로 꺼진 상태에서 시작합니다. 스윙, 단타, 자산배분 등은 전략마다 실행 주기가 다릅니다. 실거래 전환에는 확인과 OTP가 필요합니다. 시세가 늦거나 필요한 체결 정보가 누락된 경우를 포함해 모의 환경에서 먼저 확인하세요. **전체 중지**는 봇을 멈추고 봇의 대기 주문을 취소 요청합니다. 증권사에서 처리 결과를 확인하세요. 재개할 때는 OTP가 필요합니다.

## 저장소 교체 (`json` → `sqlite`)

서버의 `STORAGE_BACKEND=sqlite` 설정은 SQLite WAL 모드를 사용합니다. 이전 JSON 자료를 옮길 때는 실행 중인 서비스를 중지하고 백업한 뒤, 원래 데이터 경로와 대상 경로를 확인합니다. 아래는 기본 경로를 사용하는 기존 이관 도구입니다.

```bash
cd server && .venv/bin/python -m app.storage.sqlite_store ./data
```

## 배포 (Oracle Cloud)

MightyWork 와 같은 VM 에 올라가며, nginx 가 도메인으로 나눈다 (`mightytrade.duckdns.org` → 127.0.0.1:5001, `mightywork.duckdns.org` → 127.0.0.1:8000). 두 저장소는 같은 배포 구조를 쓴다:

| 파일 | 내용 |
|---|---|
| `scripts/deploy.sh` | 공통 스크립트 (두 저장소 동일 파일) |
| `deploy/app.conf` | 앱별 값(경로·도메인·서비스·헬스 체크)과 설치 단계(`remote_install` 등) |
| `deploy/nginx.conf` | nginx 사이트 템플릿 (처음 설치 때만 복사, 이후 certbot 이 고친 파일 유지) |
| `deploy/mighty-trade-api.service` | systemd 유닛 (바뀌면 업데이트 때 자동 반영) |
| `deploy/.env.deploy` | 접속 정보 `DEPLOY_HOST`, `DEPLOY_KEY` (git 제외) |

```bash
./scripts/deploy.sh            # 업데이트: main 에 푸시한 뒤. 서버 git pull·의존성·재시작 + 클라이언트 로컬 빌드 업로드
./scripts/deploy.sh setup      # 처음 설치 (반복 실행 안전): 패키지·clone·systemd·nginx·HTTPS
./scripts/deploy.sh status     # 서비스 상태·헬스 체크
./scripts/deploy.sh logs 200   # 서비스 로그
```

처음 설치 전에 할 일:

1. VCN Security List와 OS 방화벽(`iptables` + `netfilter-persistent save`)에서 80/443 개방, 시간대 `Asia/Seoul`
2. DuckDNS 도메인을 VM 공인 IP로 지정
3. VM 에 `/opt/mighty-trade/server/.env` 작성 (권한 600): `FLASK_ENV=production`, 새 `SECRET_KEY`·`ENCRYPTION_KEY`, `COOKIE_SECURE=true`, `DATA_DIR`, `GOOGLE_CLIENT_ID`, `ADMIN_EMAILS` — `setup` 은 이 파일을 만들지 않는다
4. 외부 설정: Google OAuth 클라이언트의 승인된 JavaScript 원본에 `https://<도메인>`, 토스 WTS 허용 IP에 VM 공인 IP

서버의 `server/.env`와 `server/data/`는 서버에만 있다. `ENCRYPTION_KEY`를 잃으면 저장된 토스 키와 OTP를 복구할 수 없으니 따로 백업한다.

## 주요 기능 이력

- [x] 마켓 데스크에서 종목 요약, 관심 뉴스, 공시·재무, 조건 검색, 가격 비교, 계산·알림, 금리·경제 제공
- [x] 호가 잔량 기반 예상 체결, 보유 비중·가격 변동 실험, 주문 전송 결과와 미확인 상태 표시
- [x] 토스 시세·차트·종목검색 (`TossProvider`)
- [x] 토스 계좌 조회 (보유종목·매수가능금액), 조건주문 OCO 익절/손절
- [x] 일반 주문 (지정가/시장가, 정정·취소, 실시간 체결 알림)
- [x] 자동매매 봇 (스윙봇·단타봇·리밸런싱 봇, 모의/실거래)
- [x] 미국 종목 영문명 검색 (`/stocks` 배치 조회로 백필)
- [x] investing.com 종목 바로가기 링크 제공 (외부 링크로 전환, 미구현 프로바이더 제거)
- [x] 주문 API에서 금액 검증, 주문 번호와 일일 한도 확보, 증권사 전송과 결과 기록
- [x] 퀀트 랩 1단계: 단일 종목 백테스트 + 스윙 7종·단타 4종
- [x] 퀀트 2단계: 파라미터 최적화 히트맵, 워크포워드, 몬테카를로
- [x] 퀀트 3단계: ETF 자산배분/듀얼모멘텀/VAA/리스크패리티/올웨더 (포트폴리오, 리밸런싱)
- [x] 저장소 백엔드: SQLite(WAL 모드) + JSON→SQLite 마이그레이션 유틸리티
