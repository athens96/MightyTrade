# Changelog

이 프로젝트의 주요 변경 사항은 [Semantic Versioning](https://semver.org/lang/ko/) 규칙에 따라 기록됩니다.

## [0.8.2] - 2026-12-11

### Security
- **긴급 `serde_json` 보안 업그레이드 및 무인증 웹훅 방어 강화 (`MT-54`)**:
  - **의존성 패치 (`server-rs/Cargo.toml`, `server-rs/Cargo.lock`)**: `serde_json`을 `1.0.154` → **`1.0.157`** 이상으로 업그레이드해 **`RUSTSEC-2026-0650`**(`$serde_json::private::RawValue` 재귀 한도 우회 스택 오버플로 DoS), **`RUSTSEC-2026-0649`**, **`RUSTSEC-2026-0659`** 취약점을 해결하고 `Cargo.toml` 최소 버전을 `1.0.157`로 고정.
  - **무인증 웹훅 심층 방어 (`autotrade/routes.rs`, `autotrade/telegram.rs`, `autotrade/webhook.rs`)**:
    - 외부 공개 웹훅 엔드포인트(`POST /api/autotrade/webhook/{bot_id}`, `POST /api/autotrade/telegram/webhook/{user_id}`)에 **64 KiB 요청 본문 크기 상한(`DefaultBodyLimit`)** 적용 (초과 시 즉시 `413 Payload Too Large` 차단).
    - 텔레그램 웹훅은 JSON 파싱 전에 `X-Telegram-Bot-Api-Secret-Token` 및 사용자 승인 상태를 선검증하고, 외부 신호 웹훅도 JSON 파싱 전에 속도 제한·봇 존재 여부·헤더 비밀 토큰을 선검증하도록 강화.
  - **회귀 테스트 (`tests/security_hardening_review.rs`)**: 256단계 중첩 `$serde_json::private::RawValue` 페이로드 차단, 무인증 선검증, 64 KiB 초과 본문 `413` 거부 검증 추가.

## [0.8.1] - 2026-12-11

### Added
- **포트폴리오 최적화 고도화 (`Ledoit-Wolf · CVaR · HERC · 정수 주식 배분`) 및 과적합 차단 CPCV/PBO 검증 (`MT-40`)**:
  - **Ledoit-Wolf 공분산 축소 & CVaR · HERC 모델 (`quant/portfolio.rs`, `PortfolioView.tsx`)**: 표본 공분산 추정 노이즈를 수학적으로 완화하는 Ledoit-Wolf 축소를 적용하고, 폭락 꼬리 위험을 최소화하는 **CVaR(조건부 위험가치) 최소화** 모델과 상관관계 클러스터 기반 **HERC(계층적 동일 리스크 기여)** 모델을 추가(총 15종 자산배분 모델).
  - **정수 주식 배분 (`Discrete Allocation`, `quant/portfolio.rs`, `autotrade/rebalance.rs`, `POST /api/quant/portfolio/allocate`)**: 목표 비중을 실제 매수 가능한 정수 주식 수량으로 변환하며 잔여 현금을 최소화하는 탐욕적 잔차 배분을 백테스트·리밸런싱 봇·UI에 일괄 적용.
  - **조합 퍼지 교차검증(`CPCV`) 및 과적합 확률(`PBO`) (`quant/cpcv.rs`, `quant/risk_audit.rs`, `POST /api/quant/cpcv`, `RiskAuditCard.tsx`, `WalkForwardView.tsx`)**: Purge·Embargo 구간을 둔 `C(N, k)` 조합 분할로 전략의 과적합 확률(PBO)과 OOS 샤프 분포를 계산해 6-Gate 리스크 검열 카드 및 워크포워드 화면에 표시.
- **AI 멀티 에이전트 투자위원회 종목 진단 및 노코드 커스텀 전략 빌더 (`MT-42`)**:
  - **BYOK LLM API 키 암호화 저장 및 호출 추상화 (`users/credentials.rs`, `ai/llm.rs`, `AiCommitteeKeyPanel.tsx`)**: OpenAI · Anthropic(Claude) · Google(Gemini) API 키를 Fernet 대칭키로 암호화 저장(`GET/PUT/DELETE /api/users/me/llm`)하고 응답·에러에서 평문 노출을 차단.
  - **멀티 에이전트 AI 투자위원회 (`ai/committee.rs`, `ai/routes.rs`, `CommitteePanel.tsx`, `SidePanel.tsx`, `AutoTradePage.tsx`)**: `POST /api/ai/committee/diagnose`로 4인 전문 분석가(기술적·재무·뉴스/거시·리스크) + 강세/약세 찬반 토론 + 위원장 최종 판정 리포트를 15분 캐시와 함께 제공하며, LLM 키가 없어도 무료 퀀트 기본 위원회 엔진으로 즉시 동작. 종목 상세(`🏛️ AI 위원회` 탭) 및 반자동 1클릭 승인 카드(`🏛️ AI 투자위원회 최종 점검`)에 통합.
  - **노코드 JSON DSL 커스텀 전략 빌더 (`quant/custom_strategy.rs`, `quant/routes.rs`, `autotrade/bots.rs`, `autotrade/executor.rs`, `CustomStrategyBuilder.tsx`, `QuantPage.tsx`, `BotForm.tsx`)**: 코딩 없이 18종 지표·6종 비교/크로스 연산자·AND/OR 블록으로 미래 데이터 유출 없는(Strictly Causal) 나만의 전략을 조립·저장(`custom:<id>`)·6-Gate/CPCV 백테스트·모의/자동매매 봇 연동까지 지원(실거래 전환·승인 시 기존 OTP 안전장치 필수 유지).

## [0.8.0] - 2026-12-11

### Added
- **현실적 체결·슬리피지 시뮬레이터 및 실전 슬리피지 자동 보정 (`MT-41`)**:
  - **동적 체결 시뮬레이션 (`quant/engine.rs`, `QuantPage.tsx`, `BacktestView.tsx`)**: 고정 슬리피지 외에 당일 거래량 참여율 기반 제곱근 시장 충격(`vol_impact_coeff`), 일중 변동폭 스프레드(`vol_spread_factor`), KRX/미국 거래소 호가 단위 불리 보정(`ticks::round_price`), 지정가 미체결 시뮬레이션(`strict_limit_fill`), 당일 거래량 최대 참여 비중 상한(`max_participation_pct`) 및 체결 품질 리포트 제공 (기본 레거시 모드 100% 패리티 유지).
  - **실전 봇 슬리피지 자동 보정 (`autotrade/analytics.rs`, `quant/data.rs`, `quant/routes.rs`)**: 실거래·반자동 봇 체결 기록(`fills`)의 시장별 평균·중앙값·75% 구간 슬리피지를 `/api/quant/defaults`에 자동 집계하고, 퀀트 랩 원클릭 `[실전 평균 적용]` 및 백테스트 `use_live_slippage` 역반영 지원.
- **미래 데이터 참조(Look-ahead Bias) 및 시점 정합성 자동 감사 스위트 (`MT-41`)**:
  - `quant/lookahead_audit.rs`: 내장 18종 전략 전체(스윙 7 + 퀀트151 3 + 단타 8), 7종 알고리즘 단타 추출기, 스크리너 지표 및 백테스트 체결 인과성에 대해 미래 봉 급등/급락 변조 및 일봉 강제 절단 불변성 자동 감사 테스트 구축.
- **알파·추출기 팩터 검증 랩 (`IC · RankIC · 5분위 수익률 · 회전율`, `MT-41`)**:
  - `quant/factor_lab.rs`, `FactorLabView.tsx`: `GET /api/quant/factors/catalog` 및 `POST /api/quant/factors/validate` 신설. 단타 추출기 6종과 스크리너·퀀트 알파 4종(총 10종 순수 가격·거래량 Point-in-Time 팩터)의 선행 수익률 상관도(IC·RankIC·ICIR), 5분위(Q1~Q5) 수익률 격차, 단조성, 상위 20% 회전율 및 쉬운 한글 판정 제공.
- **다중 봇 계좌 통합 노출 가드 (`Cross-Bot Exposure Guard`, `MT-41`)**:
  - `autotrade/exposure.rs`, `ExposureGuardPanel.tsx`: `GET/PUT /api/autotrade/exposure-guard` 및 통합 관제 `🛡️ 노출 가드` 탭 신설. 실제(실거래·반자동) vs 가상(모의), 국내(KR) vs 미국(US)을 분리 집계(보유 포지션 + 미체결 매수 주문 합산)해 단일 종목 금액·비중, 계좌 총 투자금, 동시 보유 종목 수, 동일 섹터 비중 상한을 초과하는 전 봇(스윙·단타·멀티단타·스캘핑·리밸런싱·순환매·적립식)의 신규 매수를 자동 축소·차단.

## [0.7.7] - 2026-12-11

### Fixed & Improved
- **시세 화면 봇 투자 목록을 현재 보유·감시 중인 종목만 표시하도록 정리 (`MT-53`)**:
  - **백엔드 잔류 후보 정리 (`multi_daytrade.rs`, `scalp.rs`, `bots.rs`)**: 모의·실거래 매도 체결 시 `last_candidates`의 잔류 `"현재 보유 종목"` 항목을 즉시 제거하고, `extract_mode != "daily"` 전환 시 과거 `daily_locked_symbols`를 정리하며 당일 재진입 차단 목록(`stopped_today`)을 API 응답에 포함.
  - **프론트엔드 시세 목록·차트 봇 스트립 정밀 필터링 (`multiDaytrade.ts`, `botFunding.ts`, `DashboardPage.tsx`, `MarketDataContext.tsx`)**: 현재 보유(`qty > 0`), 미체결 매수 진행, 또는 가동 중(`enabled`)인 봇이 오늘/고정으로 감시 중인 종목만 표시하고, 과거 매매 후 미보유·미감시 종목, 당일 차단/청산 종목, 전일 만료 `daily`/`intraday` 후보, 꺼진 봇 미보유 종목을 자동 제외. 시세 화면 복귀·새로고침 시 봇 목록을 즉시 동기화.

## [0.7.6] - 2026-12-10

### Added & Fixed
- **시세/차트 제목·목록 백그라운드 적정 주기 갱신 및 클릭 시 실시간 시세 즉시 표시 (`MT-50`)**:
  - **앱 전역 시세 워밍 (`MarketDataContext.tsx`, `Layout.tsx`, `marketRefresh.ts`)**: 다른 탭(`자동매매`·`계좌`·`퀀트`·`설정`)을 보고 있을 때도 상단 지수·장 상태(`MarketBar`)와 국내/미국 관심종목·봇 종목 목록 시세를 과도하지 않은 적정 주기(상단 30~60초, 목록 기본 20초/백그라운드 45~90초, 장 마감 시 2배 여유, 탭 비활성화 시 자동 일시정지)로 미리 갱신해 `시세/차트` 진입 시 0ms 즉시 표시.
  - **종목 클릭 시 실시간 표시 (`DashboardPage.tsx`, `useRealtime.ts`, `SidePanel.tsx`)**: 종목 클릭 시 기존 캐시 시세·캔들을 지우지 않고 즉시 표시, 단일 시세(`/api/market/quote`)와 500봉 캔들 요청 분리, 증권사 실시간 웹소켓 스트림 즉시 반영 + WS 미연결/틱 대기 시 선택 1종목만 장중 3초(장외 15초) 빠른 실시간 폴백 폴링, 차트 헤더 실시간 상태 배지 및 키움 `HHMMSS` 체결 시각 포맷 보완.
  - **백엔드 지수 요약 호출 절감 (`kiwoom.rs`, `extras.rs`)**: 코스피/코스닥 전일종가(`prevClose`) 재사용 및 300초 캐싱으로 `overview` 브로커 API 호출 50~67% 절감(키움 4회→2회, 토스 3회→1회).
- **차트 봉 주기(틱 시간) 변경 시 차트 화면 풀 맞춤 (`MT-51`)**:
  - `1m`·`5m`·`15m`·`1h`·`1d`·`1w` 전환 시 이전 주기 캔들에 `viewKey`가 선소모되던 React effect 레이스 컨디션을 제거하고, 화면 너비(데스크톱/모바일)와 캔들 수에 맞춰 좌우 끝까지 가득 차는 초기 범위(`viewport.ts`)와 가격축 `autoScale: true` 자동 복원 적용. 같은 주기 버튼 재클릭 시에도 즉시 전체 맞춤 복원.
- **모바일 시세/차트 종목 리스트 주가 자동 미표시 수정 (`MT-52`)**:
  - `watchlist`와 `bots`가 순차 로드되거나 `국내`↔`미국`을 빠르게 전환할 때 진행 중 요청(`quotesBusyRef`)과 쿨다운으로 후속 리스트 시세 요청이 드롭되던 버그를 대기 큐잉(`quotesPendingRef`) 및 누락 종목 자동 보충(자동 꺼짐 상태에서도 최초 로딩 보장 + 일시 오류 시 4초 간격 자동 재시도 + 모바일 `pageshow` 대응)으로 해결.
  - 백엔드 `get_quotes`(`toss.rs`)에 20종목 배치 청크 분할·단일 불량 종목 시 개별 폴백·토스 OHLC 병렬 조회(최대 6동시)를 적용하고, 모바일 관심종목 가격 칼럼(`.wl-right`)에 `flex-shrink: 0`을 추가.

## [0.7.5] - 2026-12-10

### Fixed & Improved
- **멀티 단타 `📌 고정 운용 종목`에서 종목 검색·관심종목 클릭 추가 지원 (`MT-49`)**:
  - 기존에는 `📌 처음 추출한 종목으로 계속 유지 (고정)` 영역에서 추출된 종목의 `×` 삭제만 가능했으나, `CustomSymbolPicker`를 직접 연동해 **종목명/티커 검색 클릭 추가 · 내 관심종목 1클릭 토글 · 코드 붙여넣기 추가 · `×` 삭제**를 한 곳에서 모두 할 수 있도록 개선.
  - 추출 미리보기 테이블 각 행에도 `✓ 담김 / + 담기` 버튼을 추가해 추출된 종목을 1클릭으로 고정 목록에 넣거나 뺄 수 있도록 보강.
  - `CustomSymbolPicker`에 관심종목 즉시 로컬 검색 매칭 및 검색 결과 없음/지연 안내 메시지를 추가.

## [0.7.4] - 2026-12-10

### Added & Improved
- **멀티 단타 직접 선택 후보군(3번 방식) 종목 검색·관심종목 클릭 선택기 UI 및 백엔드 동기화 개선 (`MT-48`)**:
  - **종목 검색 · 관심종목 클릭 선택기 (`CustomSymbolPicker.tsx`, `customSymbols.ts`, `BotForm.tsx`, `AutoTradePage.tsx`, `styles.css`)**:
    - 한글 종목명·영문 티커 실시간 검색 클릭 추가, 내 관심종목 1클릭 토글 칩·전체 담기, 선택 종목 `종목명 (코드) ×` 칩 표시, 쉼표 코드 일괄 붙여넣기 추가를 모두 지원.
    - 멀티 단타의 `추출 대상 시장 묶음 → 직접 입력 종목`(직접 고른 후보군 안에서 자동 추출) 및 `직접 지정`, 스캘핑, 순환매 봇에 일괄 적용하고 선택한 종목명을 `symbol_names`에 자동 저장.
    - 봇 상세 요약 문구에서 `후보군 custom` 대신 `🎯 직접 고른 후보군 (N종목: ...)`으로 읽기 쉽게 표시.
  - **백엔드 후보군 변경 캐시 초기화 & 종목명 보강 (`bots.rs`, `screener.rs`)**:
    - `custom_symbols` 수정 시 `source_changed`를 감지해 기존 일일 잠금 캐시(`daily_locked_symbols`)를 즉시 초기화하고 중복 티커를 자동 제거.
    - `screener::resolve_candidates("custom")`에서 관심종목·종목 사전·캐시를 통해 종목명을 자동 보강.

## [0.7.3] - 2026-12-09

### Fixed & Improved
- **실제 미국 주식 거래 시간(23/5 야간·데이마켓 · 정밀 서머타임 · 공식 휴장/조기폐장) 반영 (`MT-47`)**:
  - **23시간(23/5) 미국 캘린더·서머타임·공식 휴장일/조기폐장일 반영 (`kiwoom.rs`)**:
    - 2026년 12월 7일 나스닥·NYSE Arca 23시간 거래 체제에 맞춰 `dayMarket`(전일 `21:00 ET` ~ 당일 `04:00 ET`, 표준시 `11:00~18:00 KST` / 서머타임 `10:00~17:00 KST`) 세션을 추가.
    - UTC 날짜 근사 DST 로직을 정확한 전환 시각(`us_eastern_offset_utc`: 3월 둘째 일요일 `07:00 UTC` / 11월 첫째 일요일 `06:00 UTC`)으로 교정.
    - NYSE/NASDAQ 공식 휴장일 10종 및 조기폐장일(`13:00 ET` 마감: 독립기념일 전날·블랙프라이데이·크리스마스이브)을 반영해 휴장일 오동작 방지 및 자동매매 봇 마감 청산·브리핑 시각 정합성 확보.
  - **세션 별칭·현지 날짜 캐시·자정 경계 보완 (`extras.rs`, `extras.py`)**:
    - `overnightMarket` / `nightMarket` 별칭 지원, 시장 현지 날짜(KR=KST, US=ET) 기준 캘린더 캐시 키 전환, 한국시간 자정 이후(`00:00~06:00 KST`) 진행 중인 `previousBusinessDay` 미국 정규장 인식 보강.
  - **프론트엔드 미국 23시간 시간표 안내 및 시계 표기 보정 (`usMarketHours.ts`, `MarketBar.tsx`, `AuthShell.tsx`)**:
    - 현재 표준시/서머타임 기준 미국 23시간 전체 시간표를 상단 시장 상태바 툴팁과 로그인 띠에 자동 표시하고, `hourCycle: 'h23'`으로 자정 `24:00` 표기 현상 해소.

## [0.7.2] - 2026-12-09

### Fixed & Improved
- **키움 REST API 초당 3회(3 req/s) 호출 속도 제한 대응 및 429/유량제한 백오프 개선 (`MT-46`)**:
  - **슬라이딩 윈도우 + 최소 간격 + 동일 AppKey 공유 레이트 리미터 (`kiwoom.rs`)**:
    - 기존 `210ms`(~4.76 req/s) 단순 대기를 `KiwoomRateLimiter`로 교체해 실전투자 기본 **초당 3회**(`1100ms` 윈도우·`367ms` 최소 간격, `KIWOOM_LIVE_MAX_RPS` 환경변수 조정 가능) 및 모의투자 기본 **초당 2회**(`550ms` 최소 간격, `KIWOOM_MOCK_MAX_RPS` 조정 가능)를 엄격히 준수.
    - 같은 `(appkey, 실전/모의)` 키를 사용하는 모든 클라이언트 인스턴스 및 OAuth2 토큰 발급(`au10001`)이 하나의 공유 레이트 리미터를 사용하도록 통합.
  - **HTTP 429 + 키움 `return_code: 5` 유량제한 감지 및 공유 쿨다운·지수 백오프 (`kiwoom.rs`)**:
    - HTTP 429뿐 아니라 HTTP 200 본문의 `return_code: 5`("허용된 요청 개수를 초과하였습니다") 및 유량제한 메시지까지 감지해 `1.0초 → 2.0초 → 3.5초`(`Retry-After` 최대 5초 반영, 최대 4회 시도)로 재시도하고, 공유 `penalize()` 쿨다운으로 동시 호출자의 연쇄 429를 방지.
  - **불필요한 연쇄/중복 TR 호출 차단 및 가이드 동기화 (`kiwoom.rs`, `kiwoomGuide.ts`)**:
    - 다중 종목 시세 조회 중복 티커 제거, 미국주식 시세/캔들 거래소 폴백(`ND`/`NY`/`NA`) 루프 429 즉시 중단, 미국주식 매도가능수량 조회(`ust21070`) 정상 응답 시 불필요한 `fetch_holdings()` 중복 호출 제거.
    - 키움 연동 가이드 안내 문구를 `실전 초당 3회·모의 초당 2회`로 갱신.

## [0.7.1] - 2026-12-08

### Fixed & Improved
- **봇 실제·가상 주가 표시 영역 종목명 누락 및 잘림 수정 (`MT-45`)**:
  - **시세·봇·관제 백엔드 종목명 자동 보강 (`kiwoom.rs`, `toss.rs`, `models.rs`, `screener.rs`, `screener_data.rs`, `analytics.rs`, `autotrade/routes.rs`)**:
    - `Quote` 응답(`/api/market/quote`, `/api/market/quotes`)에 `name` 필드를 추가하고, 키움(`ka10001`·`usa20100` 응답의 종목명)·토스(`/api/v1/stocks` 1회 배치 조회 후 영구 캐시)·관심종목·내장 종목 사전·네이버/야후 공개 조회 폴백을 통합해 모든 국내·미국 종목명을 자동 해결.
    - `GET /api/autotrade/bots`, `GET /api/autotrade/bots/{id}`, `GET /api/autotrade/overview`에서도 `symbol_names`가 비어 있는 단일/적립/웹훅/스캘핑/기존 봇과 통합 관제 시트의 보유 종목명을 자동으로 채워 반환.
  - **시세/차트 봇 투자 종목 목록 레이아웃 및 이름 표시 개선 (`DashboardPage.tsx`, `botFunding.ts`, `AutoTradePage.tsx`, `styles.css`)**:
    - 관심종목·실시간 시세의 종목명을 봇 투자 종목 목록 및 차트 헤더에 통합 반영해 종목코드만 표시되던 문제 해소.
    - 좌측 사이드바 봇 주가 행(`.bot-wl-row`)을 2단 레이아웃(상단: 종목명 + 현재가, 하단: 코드·보유/수익률 뱃지 + 등락률)으로 개편해 긴 한글/영문 종목명도 잘리지 않고 선명하게 표시.

## [0.7.0] - 2026-12-08

### Added — 개인 AI 퀀트 데스크 5대 핵심 업그레이드 (`MT-35` ~ `MT-39`)
- **전문가급 성과 티어시트(Tear-Sheet) 리포트 고도화 (`MT-35`, QuantStats 벤치마킹)**:
  - `metrics.rs`에 VaR(95%), CVaR(기대손실), Tail Ratio, Ulcer Index(고통지수), 켈리 기준 비중, 벤치마크 대비 Alpha·Beta·상승/하락장 포착률, 월별·연도별 수익률 히트맵, 최악 5대 낙폭 구간(Top-5 Drawdowns), 롤링 샤프·변동성 계산 추가.
  - 퀀트 랩(백테스트·포트폴리오) 및 자동매매 개별 봇 상세에 통합 티어시트 패널(`TearSheetPanel.tsx`), 수중 낙폭(Underwater) 차트, 원클릭 HTML 저장 및 인쇄/PDF 출력 지원.
- **전 전략 일괄 비교 토너먼트 — Strategy Arena (`MT-36`, vectorbt 벤치마킹)**:
  - `POST /api/quant/arena`에서 선택한 종목·기간에 대해 내장 18종 전략 전체를 `rayon` 병렬 백테스트해 6-Gate 리스크 등급(`KEEP / 주의 / KILL`)·수익률·샤프·MDD 통합 순위표 및 수익곡선 겹쳐보기(`ArenaView.tsx`) 제공.
  - 순위표에서 1클릭으로 상세 백테스트 이동 또는 모의 자동매매 봇 생성 연결.
- **로컬 SQLite 영구 시계열 캐시 & 기업 이벤트·거시·뉴스 리서치 허브 (`MT-37`, DuckDB·yfinance·OpenBB 벤치마킹)**:
  - SQLite WAL 기반 영구 `ohlcv_cache` 테이블과 마지막 날짜 이후 증분 업데이트 로더(`ohlcv_cache.rs`)를 도입해 스크리너·백테스트·토너먼트·추출기 속도 향상 및 API `429` 부담 대폭 절감.
  - 거시지표(VIX·원/달러 환율·미 10년물 국채금리), 종목별 실적 발표일(Earnings Calendar)·재무·뉴스 헤드라인 리서치 허브(`research.rs`, `SidePanel.tsx`) 및 자동매매 봇 **"실적 발표일 전후 N일 신규 진입 회피"** 안전 필터 추가.
- **실전 봇 운영 고도화: 텔레그램 양방향 원격 제어 · 시간별 목표 익절 곡선(ROI) · 다층 보호막 (`MT-38`, Freqtrade 벤치마킹)**:
  - 텔레그램 양방향 명령 수신(`telegram.rs`, 등록된 `chat_id` 화이트리스트 인증)으로 `/status`, `/profit`, `/pause`, `/stop_all`(비상 중지), `/approve <OTP>`(반자동 주문 승인) 원격 실행 지원.
  - 진입 후 경과 시간에 따라 목표 익절률을 단계적으로 낮추는 **시간별 목표 익절 곡선(`Minimal ROI`)**과 단기 시간창 내 연속 손절·저수익 구간 자동 쿨다운/잠금 **다층 보호막(`protections.rs`)** 및 프리셋 UI(`BotForm.tsx`) 추가.
- **MightyTrade MCP 서버 구축 — Claude·ChatGPT·Gemini 연동 AI 퀀트 데스크 (`MT-39`, OpenBB·LangGraph 벤치마킹)**:
  - `/api/mcp` JSON-RPC 2.0 MCP 서버(`mcp/mod.rs`)와 권한 스코프 분리 토큰 발급/폐기 UI(`mcp/tokens.rs`, `McpDeskPanel.tsx`), AI 클라이언트별 연결 가이드 제공.
  - 시세/차트 진단·스크리너·백테스트·전 전략 비교·포트폴리오·6-Gate 검열·계좌/봇 조회·모의 봇 생성·반자동 주문 제안까지 지원하며, 무인 실거래 직접 주문은 엄격히 차단.

### Security, Correctness, Performance & UX Hardening
- **보안 강화 (`018de39`)**: 비상 중지(`halted`) 상태에서 텔레그램·MCP 승인/제안 차단, 정지 계정 차단, OTP 에코 방지, 심볼/프롬프트 인젝션 및 리서치 뉴스 URL/XSS/CSP·티어시트 입력 크기 제한 가드 적용.
- **정합성 보강 (`80ce31e`)**: 다층 보호막 잠금 해제 데드락 방지(긴 잠금 유지·재활성화 시 초기화), 최대 기간 OHLCV 캐시 절단 방지 및 손상 캔들 차단, 비정렬/중복 타임스탬프 티어시트 정규화.
- **성능 최적화 (`50e0b00`)**: Arena 경량 실행 경로·티어시트 사전 계산 중복 제거, 비동기 리서치/MCP 병렬 조회, 리서치 캐시 상한 관리, MCP 토큰 `last_used` 쓰기 스로틀링.
- **UX 마감 (`32f1727`)**: 티어시트 인쇄/PDF 출력 개선, 보호막 프리셋 및 주의 안내, 클립보드 복사 폴백, 리서치 재시도 버튼 추가.

## [0.6.6] - 2026-12-08

### Added & Improved
- **봇 실제 투자 vs 가상 투자 시트·차트 완전 분리 표시 (`MT-44`)**:
  - **백엔드 분리 시계열·투자 현황 시트·이중 장부 API (`analytics.rs`, `bots.rs`)**:
    - `/api/autotrade/overview`에 실제 자금 전용 시계열(`live_series`)과 가상 자금 전용 시계열(`paper_series`)을 독립 제공(각 자금군이 실제로 실행된 날짜만 사용해 타임라인·Y축 왜곡 방지 및 최신 실시간 평가자산 반영)하고, 봇별 원금·투입금·현금·평가자산·손익·수익률·보유종목 요약이 담긴 분리 시트(`sheets.real`, `sheets.virtual`) 추가.
    - `bots::public()`에 `ledgers: { real, virtual }`을 함께 내려주어, 봇 모드를 전환한 뒤에도 실제 투자 기록과 가상 투자 기록을 따로 조회 가능.
  - **자동매매 통합 관제 분리 차트·시트 (`OverviewPanel.tsx`, `styles.css`)**:
    - 기존 1개 겹침 곡선 차트를 **💰 실제 투자 차트(주황 실선)**와 **🧪 가상 투자 차트(하늘 점선)** 2개의 독립 차트 카드로 분리하고, `수익률 (%)` / `평가금액 (원)` 전환 및 호버 상세 제공.
    - **💰 실제 투자 현황 시트**와 **🧪 가상 투자 현황 시트**를 2개의 독립 표(하단 원화 환산 합계 행 + `CSV 저장` 버튼)로 신설하고, `체결 성적표`·`실행 스케줄` 탭도 실제/가상 시트로 완전 분리.
  - **개별 봇 상세 실제·가상 장부 분리 보기 (`AutoTradePage.tsx`)**:
    - 개별 봇 하단에 `[💰 실제]`, `[🧪 가상]`, `[⚖️ 따로 비교]` 장부 전환 탭과 실행 로그 실제/가상 필터를 추가해 모드 변경 없이 실제·가상 차트와 매매/리밸런싱 시트를 독립 비교 가능.
  - **시세/차트 화면 봇 실제·가상 종목 및 차트 오버레이 분리 (`DashboardPage.tsx`, `TradingChart.tsx`, `botFunding.ts`)**:
    - `시세/차트` 좌측 사이드바에 **💰 봇 실제 투자 종목**과 **🧪 봇 가상 투자 종목**을 별도 섹션(실시간 시세·미니 캔들·보유 수량/수익률 뱃지)으로 구분 표시.
    - 봇이 투자 중인 종목 차트 상단에 실제/가상 투자 봇 요약 스트립과 개별 표시 토글을 제공하고, 캔들 차트 위에 **실제 평단 실선·매매 마커(주황)**와 **가상 평단 점선·매매 마커(하늘)**를 구분 표시.

## [0.6.5] - 2026-12-04

### Fixed & Improved
- **모바일 자동매매 화면 하단 메뉴 사라짐 수정 및 전 화면 SPA 고정 네비게이션 셸 전환 (`MT-34`)**:
  - **모바일 SPA 고정 앱 셸 (`styles.css`, `Layout.tsx`)**:
    - 모바일(`<= 768px`) 앱 셸(`.app`)을 `height: 100dvh; overflow: hidden` 고정 Flex 레이아웃으로 전환해, 상단 헤더(`.topbar`)와 하단 탭 메뉴(`.tabbar`)가 스크롤·주소창 변화·콘텐츠 길이에 관계없이 항상 화면 위·아래에 고정되도록 개선(활성 탭 상단 강조 바 추가).
    - 본문 영역(`<main>`)만 내부에서 부드럽게 스크롤되도록 분리하고, 하단 탭 전환 시 스크롤을 자동으로 맨 위로 초기화하며 현재 활성 탭을 다시 누르면 부드럽게 맨 위로 이동.
  - **자동매매 모바일 가로 넘침 근본 수정 (`styles.css`)**:
    - `.autotrade-body`가 데스크톱 `align-items: start`를 모바일 세로 Flex에 그대로 상속해 `.bot-list`·`.bot-detail`이 화면 너비를 넘어(933px) 하단 메뉴가 화면 아래로 밀리던 버그를 `align-items: stretch; width: 100%; min-width: 0`으로 근본 수정.
    - `.trades-wrap`·`.bot-group-items`·`.bot-log`·`.fund-tab`·전 페이지 컨테이너에 가로 폭 제약을 보강해 `390×844` / `360×800` 전 6개 화면 가로 넘침 0건 확보.
  - **데스크톱·태블릿 상단 메뉴 상시 고정 (`styles.css`)**:
    - `.topbar`를 `position: sticky; top: 0`으로 고정해 자동매매·설정 등 긴 화면에서도 상단 메뉴가 항상 보이도록 개선.

## [0.6.4] - 2026-12-03

### Fixed & Improved
- **실거래·반자동 평가금액 고착 및 키움 체결 누락 버그 수정 + 누적 실현손익 기반 복리 예산 적용 (`MT-33`)**:
  - **실시간 실거래 평가자산 계산 (`bots.rs`, `multi_daytrade.rs`, `scheduler.rs`)**:
    - `state_equity_and_invested`가 실거래(`live`/`semi`)에서 과거 `equity.last()`에 고정되던 버그를 수정해, 체결·시세 변동·운용 자금(`capital`) 수정 즉시 실시간 **`원금 + 누적 실현손익 + 평가손익`**을 계산하도록 수정.
    - 스케줄러(`scheduler.rs`)에서 실거래/반자동 체결 직후 및 보유 포지션 보유 중 장중 2분마다 최신 시세(`last_price`/`last_prices`)와 당일 `equity`를 자동 동기화.
  - **누적 실현손익 기반 주문 예산 (`bots::live_effective_capital` / `live_remaining_budget`)**:
    - 전 실거래·반자동 봇(`multi_daytrade`, `scalp`, `executor`, `semi`, `rebalance`, `rotation`, `dca`, `webhook`)의 매수 예산을 초기 고정 원금이 아닌 **`max(0, 원금 + 누적 실현손익)`**으로 전환(수익 시 복리 증액, 손실 시 자동 축소)하고, 보유 원가·미체결 매수 예약금을 차감한 잔여 한도 및 반자동 멀티/스캘핑 슬롯 분할 적용.
  - **키움증권 체결 동기화 및 주문 UI 수정 (`kiwoom.rs`, `executor.rs`, `rebalance.rs`, `scalp.rs`, `OrdersSection.tsx`, `OrderTicket.tsx`)**:
    - 키움 주문 응답(`list_orders`)에 표준 `execution: { filledQuantity, averageFilledPrice }` 및 `orderedAt` 필드를 추가하고, 모든 `reconcile_live`가 중첩/최상위 필드를 모두 수용하며 체결 즉시 `last_price`/`last_prices`·`equity`를 갱신하도록 수정.
    - `OrdersSection.tsx` 키움 체결가 방어 표시 및 `OrderTicket.tsx` 종목 전환 시 최신 현재가 자동 동기화 보강.

## [0.6.3] - 2026-12-02

### Added & Improved
- **멀티 단타봇 생성 시 픽한 종목·자동 선택 종목 즉시 표시 (`MT-32`)**:
  - **생성·설정 변경 시 초기 선택 종목 자동 초기화 (`multi_daytrade.rs`, `bots.rs`, `routes.rs`)**:
    - `POST /api/autotrade/bots`(및 후보 소스 변경 `PUT`) 직후 `initialize_candidates`가 즉시 동작해 직접 픽한 종목(`custom_list`)·처음 추출 고정 종목(`once`)·오늘 자동 선택 종목(`daily`)·장중 자동 선택 종목(`intraday`)과 한글/영문 종목명(`symbol_names`)·초기 후보 목록(`last_candidates`)을 봇에 바로 저장.
  - **봇 목록 카드·봇 상세 상단·봇 생성 창 선택 종목 표시 (`AutoTradePage.tsx`, `BotForm.tsx`, `lib/multiDaytrade.ts`, `styles.css`)**:
    - 왼쪽 **봇 목록 카드**에 멀티 단타봇의 선택 종목 칩(최대 3개 + `+N` 요약, 호버 시 전체 종목명·코드)을 즉시 표시.
    - **봇 상세 화면 상단**에 모든 추출 방식(`직접 픽` / `처음 추출 고정` / `오늘 자동 선택` / `장중 자동 선택`)의 감시 종목을 `종목명 (코드)` 칩으로 상시 노출(보유 중인 종목은 녹색 `보유` 강조)하고 바로 옆에 `🔄 다시 추출` / `🔍 종목·신호 갱신` 버튼 제공.
    - **봇 생성 창**에서 **`📅 매일 새로 추출로 적용`** 클릭 시에도 오늘 자동 선택될 종목 칩을 즉시 미리 보여주고, `직접 지정` 입력 시에도 픽한 종목을 종목명과 함께 칩으로 확인 가능.

## [0.6.2] - 2026-12-01

### Added
- **래리 윌리엄스 멀티 변동성 돌파 후보 종목 갱신 방식 선택 — 매일 새로 추출 vs 처음 추출 종목 유지 (`MT-31`)**:
  - **후보 종목 갱신 방식 (`extract_mode`: `daily` | `once` | `intraday`, `bots.rs`, `multi_daytrade.rs`, `semi.rs`)**:
    - `📅 매일 새로 추출 (daily)`: 매 거래일 최초 실행 시 1회 자동 추출(`daily_locked_date`, `daily_locked_symbols`)해 당일 장중엔 흔들림 없이 감시하고 다음 거래일에 자동 갱신(변동성 돌파 기본값).
    - `📌 처음 추출한 종목으로 계속 유지 (once)`: 최초 추출한 종목 리스트(`locked_symbols`, `locked_at`)를 봇에 영구 고정해 직접 변경·재추출하기 전까지 매일 같은 종목들로 꾸준히 운용(모의→반자동→실거래 전환 시에도 유지).
    - `🔄 장중 실시간 재추출 (intraday)`: 장중 거래량·급등 변화에 맞춰 매 스캔마다 후보군 실시간 교체.
  - **수동 후보 재추출 API (`POST /api/autotrade/bots/{bot_id}/refresh-candidates`, `routes.rs`)**:
    - `once`·`daily` 모드 봇에서 사용자가 원할 때 언제든 최신 기준으로 후보 종목을 다시 추출해 갱신 가능.
  - **프론트엔드 UI (`BotForm.tsx`, `AutoTradePage.tsx`, `autotrade.ts`, `styles.css`)**:
    - 단타봇 생성 창의 래리 윌리엄스 추천 세팅 카드를 **`📅 매일 새로 추출로 적용`** / **`📌 처음 추출 종목 유지로 적용`** 2종 선택 버튼으로 개편하고, 고정 모드 선택 시 즉시 추출 종목 칩 미리보기·개별 제외·재추출 지원.
    - 봇 상세 화면에 현재 갱신 방식 배지, 고정/당일 추출 종목 목록, **`🔄 후보 종목 다시 추출`** 버튼 추가.

## [0.6.1] - 2026-12-01

### Added & Improved
- **래리 윌리엄스 변동성 돌파 멀티 종목 전용 최적화 (`MT-30`)**:
  - **10번째 종목 추출기 `🎯 저노이즈 변동성 돌파 최적주` (`larry_low_noise`, `server-rs/src/autotrade/extractors.rs`)**:
    - 최근 20일 평균 노이즈 비율(`1 - |종가-시가| / (고가-저가)`)이 낮아 위아래 흔들림이 적고 깔끔하게 추세를 타는 상승 추세(`종가 ≥ 20일선 또는 5일선`)·충분한 일일 변동폭(`ATR ≥ 1.4%`)·유동성 종목을 자동 선별.
  - **종목별 동적 노이즈 K (`use_noise_k`, `bots.rs`, `multi_daytrade.rs`)**:
    - 멀티 변동성 돌파 봇에서 고정 `K` 대신 각 후보 종목 고유의 20일 평균 노이즈 비율(`0.25~0.85` 안전 범위)을 종목별 `K`로 자동 적용해 깔끔한 종목은 빠르게 돌파 진입하고, 노이즈가 큰 종목은 더 확실한 돌파만 허용.
  - **실시간 돌파가·거리(%) 추적 및 실전 안전장치 (`multi_daytrade.rs`)**:
    - 후보 평가 응답에 `today_open`, `trigger_price`, `distance_pct`, `applied_k`, `noise_ratio` 노출.
    - 3단계 당일 시가 조회(`실시간 시세 시가 → 당일 일봉 시가 → 당일 첫 5분봉 시가`, 미수신 시 안전 대기), 실거래 미체결 주문 중복 제출·슬롯 초과 방지(`pending_sell_syms` / `pending_buy_syms`), 당일 진입·익절 후 동일 종목 무한 재진입 루프 차단 적용.
  - **전용 UI (`BotForm.tsx`, `AutoTradePage.tsx`, `styles.css`)**:
    - 단타봇 생성 창에 **`⚡ 래리 윌리엄스 멀티 변동성 돌파 추천 세팅 (1클릭 적용)`** 버튼과 **`🎯 종목별 동적 노이즈 K 자동 적용`** 토글 추가.
    - 변동성 돌파 멀티 봇 상세 화면에 **`⚡ 변동성 돌파 실시간 감시`** 전용 테이블(`오늘 시가`, `현재가`, `목표 돌파가 (K)`, `돌파 거리`, `추출 근거`, `전략 판정`) 제공.

## [0.6.0] - 2026-12-01

### Added
- **멀티 종목 단타 봇 (`multi_daytrade`) 및 9종 플러그인형 종목 추출 로직 (`MT-29`)**:
  - **9종 단타용 종목 추출기 (`server-rs/src/autotrade/extractors.rs`)**:
    - 수동·연동형 3종: `📋 직접 지정 종목 리스트` (`custom_list`, 최대 20종목), `⭐ 내 관심종목 자동 연동` (`my_watchlist`), `🟣 영웅문 HTS 조건검색식` (`kiwoom_condition`, 키움 국내 전용).
    - 알고리즘 자동 추출형 6종(공개 시세 캐시 스캔으로 증권사 `429` 부담 제로, 3분 TTL 캐시):
      - `🔥 거래량 폭발 · 대금 급증 주도주` (`volume_surge`)
      - `⚡ 변동성 확대 · 에너지 돌파 종목` (`volatility_expansion`, ATR% + 최근 7일 대비 변동폭 확장 / 스퀴즈 돌파)
      - `🚀 시초가 갭 · 당일 탄력 급등주` (`gap_movers`)
      - `🌙 종가베팅 주도주 (강한 마감 · 신고가 근접)` (`closing_leaders`, IBS + 20일 고점 근접)
      - `🧲 단기 과매도 반등 후보 (RSI·세일 구간)` (`oversold_rebound`, RSI(2)/RSI(14)/IBS + 60일선 추세)
      - `🏦 외국인·기관 쌍끌이 수급 주도주` (`smart_money_surge`, 국내 전용)
    - 추출기 메타 조회(`GET /api/autotrade/extractors`) 및 실시간 추출 미리보기(`POST /api/autotrade/extractors/preview`) API 추가.
  - **멀티 종목 단타 봇 엔진 (`server-rs/src/autotrade/multi_daytrade.rs`)**:
    - 기존 단일 종목 단타봇과 별도로 `단타봇 → 🔥 멀티 종목 단타` 모드를 추가해 8종 전체 단타 전략(VWAP 첫 눌림목·당일고가 고가놀이·음봉→양전·ORB·VWAP 회귀·종가베팅·변동성 돌파·오프닝 갭 회귀)을 여러 후보 종목에서 동시에 스캔·매매.
    - 상위 `scan_limit`(2~15)종목 감시, `max_positions`(1~5) 슬롯 균등 자금 배분, 하루 최대 매매 횟수 제한, 공통 손절/익절/트레일링 보호막, 손절 종목 당일 재진입 차단, 분봉 마감 10분 전 강제 청산, 종가베팅 마감 25분 전 진입·익일 시초가 청산, 반자동 1클릭 승인 및 실거래 체결 동기화 지원.
  - **스캘핑 봇 추출기 연동 (`scalp.rs`, `BotForm.tsx`)**:
    - 기존 `⚡ 스캘핑 봇`의 후보 소스에 `🔥 자동 종목 추출 로직`을 추가해 영웅문 조건식 없이도 6종 알고리즘 추출기로 스캘핑 후보군 자동 공급 가능.
  - **프론트엔드 UI (`BotForm.tsx`, `AutoTradePage.tsx`)**:
    - 단타봇 생성 시 `🎯 단일 종목 단타` / `🔥 멀티 종목 단타` 1클릭 전환, 종목 추출 로직 선택 및 **`🔍 추출 종목 미리보기`** 실시간 확인 표, 봇 상세 화면에 `🔥 멀티 단타 보유 포지션` 및 `🔍 추출 후보 & 전략 신호 스캔` 테이블 추가.

## [0.5.4] - 2026-11-30

### Added & Improved
- **자동매매 봇 실제 금액(실거래·반자동) vs 가상 금액(모의투자) 구분 표시 (`MT-28`)**:
  - **자금 구분 필터 탭 & 그룹화된 봇 목록 (`AutoTradePage.tsx`, `lib/botFunding.ts`, `styles.css`)**:
    - 자동매매 화면 상단에 `전체 봇 / 💰 실제 금액 (실거래·반자동) / 🧪 가상 금액 (모의투자)` 필터 탭과 가동 수·원화/달러 합계 표시 추가.
    - 봇 목록을 **💰 실제 금액 봇**(`실거래` 빨간 포인트 / `반자동` 주황·금색 포인트)과 **🧪 가상 금액 봇**(`모의` 하늘색 점선 포인트) 그룹으로 분리하고, 각 카드에 배정 원금과 현재 평가액을 구분 표기.
  - **통합 관제 2단 비교 대시보드 (`OverviewPanel.tsx`)**:
    - 실제 금액 카드(`💰 실제 금액`)와 가상 금액 카드(`🧪 가상 금액`)를 나란히 배치해 원금·평가액·손익·투입 금액·국내(KRW)/미국(USD) 세부 금액을 완전히 분리 집계하고, 클릭 한 번으로 해당 자금 봇만 필터링 지원.
    - 수익률 추이 차트(실선: 실제 / 점선: 가상), 체결 성적표, 실행 스케줄, 중복 종목 경고 배지까지 실제·가상 구분과 연동.
  - **봇 상세 화면 구분 배너·자산 타일·웹훅 타일 수정 (`AutoTradePage.tsx`, `BotForm.tsx`)**:
    - 봇 상세 상단에 실거래/반자동/모의 자금 구분 배너 추가, 평가자산 타일과 차트 색상을 실제/가상으로 차별화, 웹훅 봇의 매매 횟수 타일 표시 오류 수정.
  - **백엔드 분리 지표 & 일일 브리핑 분리 (`server-rs/src/autotrade/bots.rs`, `analytics.rs`, `notifier.rs`)**:
    - `bots::public`에 `funding` (`real` | `virtual`), `equity_now`, `invested_now`, `pnl_now` 노출 및 `analytics::build_overview`에 `live_bots`·`semi_bots`·`paper_bots`·`cash_krw`·`pending_approvals`·`tripped` 추가, 실전 봇 우선 정렬 적용.
    - 장 마감 일일 브리핑(`notifier.rs`)에서 실제 자금 봇 성과와 가상(모의) 자금 봇 성과를 합산하지 않고 별도 섹션으로 분리 보고.

## [0.5.3] - 2026-11-26

### Fixed
- **시세/차트 증권사 API 호출 폭주(`429`·락 병목) 및 토큰 동기 파일락 블로킹 긴급 수정 (`MT-27`)**:
  - **5분 당일 OHLC 캐시 + 60초 실패 음성 캐시 + 3초 시세 마이크로캐시 (`server-rs/src/market/toss.rs`)**: 시가·전일종가 조회용 일봉 호출을 종목당 5분에 최대 1회로 제한(장중 고가·저가는 실시간 현재가로 메모리에서 즉시 갱신)하고, 일봉 캐시 TTL을 `60초`로 복원하여 반복 시세 폴링으로 인한 증권사 `429` 호출 제한 폭주 원천 차단.
  - **키움 다중 시세 `429` 조기 중단 & 토큰 락 비동기 안전화 (`kiwoom.rs`, `toss.rs`)**: 다중 종목 시세 조회 중 `429`/네트워크 오류 시 남은 종목 연쇄 호출 중단, 토큰 재발급 HTTP 호출(`.await`) 중 동기 파일락을 쥐지 않도록 스코프 분리, `/api/health`에 SQLite 상태(`db: "ok"`) 포함.
  - **프론트엔드 폴링 최적화 (`DashboardPage.tsx`, `MarketBar.tsx`)**: 기본 시세 자동 갱신을 10초(`10초/20초/60초/끄기`)로 완화하고 일봉 차트 전체 재조회를 60초(마지막 봉은 시세·SSE 틱으로 실시간 패치), 시장 온도(`regimes`)를 5분으로 분리했으며, 탭 복귀 3초 쿨다운 및 시세 지연 오류 표시 추가.

## [0.5.2] - 2026-11-25

### Changed
- **시세/차트 관심종목 미니 캔들 왼쪽 정렬 (`MT-26`)**:
  - 각 관심종목 행의 실시간 당일 미니 캔들(`WatchCandle`)을 종목명 왼쪽으로 이동해 모든 종목의 캔들과 종목명이 세로로 일직선 정렬되도록 개선.

## [0.5.1] - 2026-11-25

### Added & Improved
- **시세/차트 관심종목 오른편 실시간 당일 캔들 & 주기적 자동 갱신 강화 (`MT-26`)**:
  - **관심종목 실시간 당일 미니 캔들 (`WatchCandle`, `server-rs/src/market/models.rs` · `kiwoom.rs` · `toss.rs`)**:
    - `Quote` 응답에 당일 `open`·`high`·`low`·`prev_close`를 포함(키움 `ka10001`/`usa20100` 추가 호출 0건, 토스 `/api/v1/prices` + 일봉 폴백 및 실시간가 반영).
    - 각 관심종목 오른편에 양봉(빨강)·음봉(파랑)·보합(회색) 몸통과 윗/아랫꼬리, 전일종가 점선 기준선을 그리는 미니 캔들 SVG 및 상세 OHLC·장중 위치(%) 한글 툴팁 표시.
  - **주기적 시세·금액 자동 갱신 강화 (`DashboardPage.tsx`, `MarketBar.tsx`, `market/routes.rs`)**:
    - 관심종목 시세 자동 갱신 주기를 기본 **5초**로 단축하고, 상단 상태 바에서 `자동 5초 → 15초 → 30초 → 꺼짐` 전환·마지막 갱신 시각(`HH:MM:SS`)·`↻` 즉시 새로고침 버튼 제공.
    - 브라우저 탭 복귀(`visibilitychange`/`focus`) 시 즉시 갱신, 시세 변동 시 상승(빨강)/하락(파랑) 시각 플래시, 선택 종목 실시간 체결(SSE) 틱을 관심종목 행·미니 캔들·메인 차트 마지막 봉까지 동시 반영.
    - `/api/market/quote`·`/quotes`·`/candles`·`/overview`·`/orderbook`에 `Cache-Control: no-store` 및 `fetch(..., { cache: 'no-store' })` 적용, 일봉 캐시 TTL 단축(`60s → 15s`).

## [0.5.0] - 2026-11-25

### Added
- **《151 Trading Strategies》 핵심 퀀트 기법 4종 국내·미국 현물 주식 이식 (`MT-25`)**:
  - **신규 스윙 전략 3종 추가 (`server-rs/src/quant/strategies/quant151.rs`, 총 18종 전략)**:
    - `[151전략] HP 필터 추세추종` (`hp_filter`, 8.1절): 거시경제학의 Hodrick–Prescott 필터로 주가 노이즈를 걷어낸 뒤 부드러운 추세선 위에서 단기/장기 이동평균 교차로 매매. 대칭 5대각 촐레스키(Cholesky)로 매 봉마다 과거 윈도우만 롤링 계산해 미래 참조(Look-ahead) 원천 차단.
    - `[151전략] kNN 과거 유사 패턴 매칭` (`knn`, 3.17절): 5·20·60일 가격 이격과 5·20일 거래량 비율 피처를 과거 학습 구간에서만 정규화해 오늘과 가장 닮은 과거 `k=⌊√학습일⌋`일의 T일 뒤 수익률 평균으로 예측 (진입 `z1` · 청산 `z2` 히스테리시스 적용, 최근 `T`일 미래 누수 차단).
    - `[151전략] WorldQuant 알파 콤보 앙상블` (`alpha_combo`, 3.20절 Kakushadze–Yu 2017): 이평·모멘텀·채널돌파·평균회귀·거래량 추세 5개 계열 36개 세부 알파의 최근 M일 실현 수익률에서 공통 요인을 회귀분석으로 제거하고, 잔차(고유 실력) 가중치로 합산하는 현물 롱-온리 메가 신호.
  - **신규 포트폴리오 자산배분 모델 추가 (`server-rs/src/quant/portfolio.rs`, 총 13종 모델)**:
    - `[151전략] 공분산 최대 샤프 최적화 (C⁻¹E)` (`cov_max_sharpe`, 3.18절 응용): 리지 정규화 공분산 역행렬로 변동성과 상관관계를 자동 조절하고, 현물 롱-온리 제약 + 단일 종목 최대 비중 상한(`max_weight_pct`) + 하락장 최소분산(GMV) 자동 방어 폴백 제공 (포트폴리오 백테스트 및 리밸런싱 봇 공용).
  - **6-Gate 리스크 매니저 자동 검열 (`server-rs/src/quant/risk_audit.rs`, `client/src/components/quant/RiskAuditCard.tsx`)**:
    - 모든 단일 전략 백테스트와 포트폴리오 백테스트 결과에 표본 충분성·소수 거래 편중·비용 차감 후 기대값(PF)·샤프 비율·최대 낙폭 생존성·단순 보유(B&H) 대비 우위 6단계 자동 판정(`KEEP / 주의 / KILL`) 카드 표시.
  - **봇 실행 안전장치 — 시세 신선도 가드 (`Stale Data Guard`, `server-rs/src/autotrade/protections.rs`)**:
    - 분봉/일봉/스캘핑 실전 봇 실행 전 시세 데이터가 지연·동결(Stale)되거나 비정상 가격인 경우 주문을 자동 보류하고 로그를 남기는 안전 가드 추가.

## [0.4.0] - 2026-11-25

### Added
- **실전 단타 고수 전략 4종 및 조건검색·체결강도 스캘핑 봇 (`MT-24`)**:
  - **실전 고수 단타 전략 4종 추가 (`server-rs/src/quant/strategies/daytrade.rs`, 총 15종 전략)**:
    - `[실전] VWAP + 9 EMA 첫 눌림목 (불플래그)` (`vwap_pullback`, 5분봉): 홍인기·Ross Cameron·Andrew Aziz 스타일 — VWAP 위 1파 상승 후 거래량이 줄어든 눌림봉 고점 돌파 진입, 9 EMA 이탈 트레일링 청산 및 마감 10분 전 강제 청산.
    - `[실전] 당일고가 · 고가놀이 거래량 돌파` (`hod_breakout`, 5분봉): 불개미·김형준(보컬)·CIS·Qullamaggie 스타일 — VWAP 위 고점 부근 좁은 횡보(고가놀이) 후 거래량 급증 돌파 진입, 가짜돌파 칼손절 및 9 EMA 트레일링.
    - `[실전] 음봉→양전(Red-to-Green) VWAP 돌파` (`red_to_green`, 5분봉): SMB Capital(Lance Breitstein) 스타일 — 장 초반 전일종가 아래 눌림 후 거래량 동반 전일종가+VWAP 동시 탈환 진입 및 목표 익절·재이탈 손절.
    - `[실전] 주도주 종가베팅 (오버나잇 단타)` (`closing_bet`, 일봉 + 전용 마감 스케줄러): 김형준·홍인기 스타일 — 장 마감 25분 전(한국 15:10 / 미국 15:40 ET) 당일 강세·고가 근접·거래량 급증 주도주 자동 진입, 다음 거래일 개장 1분 뒤 시초가 자동 청산.
  - **7번째 자동매매 봇 카테고리 — `⚡ 스캘핑 봇 (조건검색·체결강도)` (`kind: "scalp"`, `server-rs/src/autotrade/scalp.rs`)**:
    - 키움 영웅문 HTS 조건검색식(`CNSRREQ`) 또는 직접 지정 주도주 목록에서 장중 30초마다 **실시간 체결강도(%)·호가 스프레드·VWAP 위·당일 등락률 범위**를 스캔해 최강 대장주 자동 진입.
    - 칼손절·스캘핑 목표 익절·고점 트레일링·손절 종목 당일 재진입 금지·개장 황금시간대 집중 매매·하루 최대 매매 횟수 제한·장 마감 10분 전 당일 강제 청산 및 모의/반자동(1클릭 승인)/실거래 지원.
  - **프론트엔드 UI & 1클릭 연동 (`client/`)**:
    - `BotForm`에 `⚡ 스캘핑 봇` 탭·영웅문 조건검색식 드롭다운 추가, `AutoTradePage`에 스캘핑 필터·실시간 후보 체결강도 스캔 표·보유 포지션 표 추가, `paramHints`에 신규 전략 전 파라미터 쉬운 한글 툴팁 추가, 퀀트 랩 `KiwoomConditionsPanel`에서 `[⚡ 이 조건식으로 스캘핑 봇 →]` 1클릭 생성 연동.

## [0.3.1] - 2026-11-23

### Fixed
- **키움 REST API 미국주식 조회·차트·시세·주문·실시간 WebSocket 오류 전면 수정 (`MT-23`)**:
  - **공식 미국주식 TR ID·경로·요청/응답 스키마 정렬**: 키움 공식 REST API 명세(`Kiwoom-REST-API`) 기준으로 미국주식 차트(`usa06012` 일봉 · `usa06011` 분봉, `exrt_appl_tp: "0"` 달러 원시 가격 · `result_list` · `acc_trde_qty` · 미국 동부시간(ET) 분봉 타임스탬프 보정), 현재가(`usa20100`, 장외 `base_close_pric`/`pre_open_pric` 폴백 및 `prevClose` 직전 종가 포함으로 불필요한 중복 차트 호출 제거), 10호가(`usa20101`), 일별 체결(`usa20151`), 종목 목록(`usa10099`), 거래소 자동 판별(`usa10098` + `us_exch_cache` + `ND`/`NY`/`NA` 폴백), 미국 보유잔고·매도가능수량(`ust21070`), USD 예수금(`ust21110`), 미국 당일 주문/체결(`ust21510`, 키움 백엔드 응답 오타 키 `result_lsit` 및 `result_list` 동시 지원), 매수·매도·정정·취소(`ust20000`~`ust20003`, `stop_pric` 필드 포함)를 전면 정합.
  - **키움 미국주식 실시간 WebSocket(`FE`/`FT`) 분리 중계**: `/api/us/websocket` 전용 스트림(`{uid}:us`)을 추가해 미국 체결(`FE`)·10호가(`FT`) 실시간 구독(`item: [{"jmcode": ..., "stex_tp": ...}]`, `refresh: "0"`) 및 SSE 릴레이 지원.
  - **오류 투명성 및 안정화**: 단일 종목 현재가 조회 시 실제 키움 오류 메시지를 삼키지 않고 그대로 전달하고, 미국주식 상·하한가 조회 가드 추가.

## [0.3.0] - 2026-11-23

### Added
- **키움증권 공식 REST API 1~3단계 풀스택 통합 (`MT-20`, `MT-21`, `MT-22`)**:
  - **1단계 · 멀티 브로커 & 키움 REST 핵심 연동 (`MT-20`)**:
    - 사용자별 멀티 브로커 자격증명(`toss` / `kiwoom`) 및 활성 증권사 전환 API(`GET /api/users/me/brokers`, `PUT /api/users/me/broker/active`, `GET/PUT/DELETE /api/users/me/broker/kiwoom`) 추가 (브라우저 RSA-3072 + AES-256-GCM 이중 암호화 전송 및 OTP 6자리 검증 적용, 기존 토스 API 100% 하위 호환).
    - 키움 REST API 클라이언트(`server-rs/src/integrations/kiwoom.rs`) 및 통합 브로커 파사드(`BrokerClient`) 구현: OAuth2(`au10001`) 암호화 토큰 캐시·자동 갱신, 실전(`api.kiwoom.com`)·공식 모의투자(`mockapi.kiwoom.com`) 전환, 유량 제어(Rate Limiter), 국내(`ka10001`/`ka10004`/`ka10003`/`ka10059`/`ka10080`/`ka10081`/`ka10099`/`ka20001`/`kt00001`/`kt00018`/`ka10075`/`ka10076`/`kt10000~kt10003`) 및 미국(`/api/us/*`) 시세·계좌·주문·6종 자동매매 봇 라우팅 지원.
    - 설정 화면 멀티 브로커 전환 카드 + 키움 실전/공식 모의 등록 폼 + 5단계 화면별 시각적 도움말 모달(`KiwoomGuideModal`)·허용 IP 원클릭 복사 추가 및 계좌 화면 브로커 배지 표시.
  - **2단계 · 실시간 호가·체결 WebSocket SSE 중계 (`MT-21`)**:
    - `realtime/hub.rs` 멀티 브로커 확장: 키움 공식 WebSocket(`wss://api.kiwoom.com:10000/api/dostk/websocket` · 모의 `mockapi`) `LOGIN`·`PING` 에코·`REG`/`REMOVE` 동적 구독·`REAL`(`0B` 체결, `0D` 10호가) 파서를 구현하여 기존 대시보드 호가/체결 SSE 스트림과 seamless 연동.
  - **3단계 · 영웅문 사용자 조건검색식 연동 (`MT-22`)**:
    - `GET /api/kiwoom/conditions` (`CNSRLST`) 및 `GET /api/kiwoom/conditions/{seq}/matches` (`CNSRREQ`) 엔드포인트 추가.
    - 퀀트 랩 `[종목 발굴]` 탭에 `KiwoomConditionsPanel`을 추가해 영웅문4 HTS 서버 저장 조건검색식 충족 종목을 즉시 조회하고 백테스트·상위 5종 포트폴리오·자동매매 봇으로 바로 연결.

## [0.2.2] - 2026-11-23

### Added
- **설정 토스증권 Open API 연결 화면 단계별 시각적 도움말 (`MT-19`)**:
  - 설정 화면의 `토스증권 API 연결` 패널에 **토스증권 PC 웹(WTS) 로그인 → 설정(⚙️)·Open API 신청 → Client ID·Secret 복사 → 허용 IP 관리 등록 → MightyTrade 입력·6자리 OTP 검증** 5단계 실제 앱 화면 모형(시각적 목업)을 제공하는 인터랙티브 도움말 모달(`TossGuideModal`) 추가.
  - `GET /api/users/me/broker/toss`에서 로그인·승인 사용자에게 이 서비스 서버의 공인 IP(`server_ip`, 런타임 `SERVER_PUBLIC_IP` 또는 `Host` DNS 동적 확인)를 함께 안내하여, 설정 화면과 4단계 `허용 IP 관리` 화면에서 **원클릭 서버 IP 복사** 가능.
  - 3단계 요약 바로가기 카드, `Client ID` / `Client Secret` / `OTP 코드` 각 칸 옆 `? 발급 화면 보기` 바로가기, `🛡️ 보안 · 자주 막히는 Q&A` 탭(이중 암호화 원리·`403` IP 미등록·Secret 분실 재발급·1키 1접속 제한 안내), 마지막 단계 `[토스 키 입력창으로 바로 이동 →]` 자동 포커스 및 모바일 반응형 UI 적용.

## [0.2.1] - 2026-11-23

### Added
- **설정 실시간 매매 알림 · 일일 브리핑 메신저별 화면 단계별 도움말 (`MT-18`)**:
  - 설정 화면의 `실시간 매매 알림 · 일일 브리핑 연결` 패널에 **텔레그램(5단계)·디스코드(4단계)·슬랙(5단계)** 연결 방법을 실제 앱 화면 모형(시각적 목업)과 강조 말풍선으로 한 화면씩 따라 할 수 있는 인터랙티브 도움말 모달(`NotificationGuideModal`) 추가.
  - 채널 비교 카드(추천 용도·소요시간·연결 상태), 각 입력 칸(`Bot Token`, `Chat ID`, `Discord Webhook URL`, `Slack Webhook URL`) 옆 `? 발급 화면 보기` 바로가기 버튼, 원클릭 복사(`@BotFather`, `/newbot`, `@userinfobot`, `getUpdates` 주소 템플릿)·공식 페이지 링크·키보드(`←`/`→`/`Esc`) 탐색·`입력창으로 바로 이동` 자동 포커스 하이라이트 지원.
  - `📊 알림 예시` 탭에서 주문/반자동 승인 대기·체결 완료·서킷브레이커 비상 정지·장 마감 일일 성적표 브리핑 실제 도착 예시 미리보기 제공 및 모바일 바텀시트 반응형 레이아웃 적용.

## [0.2.0] - 2026-11-22

### Changed
- **백엔드 서버 전면 Rust(`axum` + `tokio` + `rusqlite`) 전환 (`MT-17`)**:
  - 기존 Python Flask + Gunicorn 백엔드를 단일 네이티브 비동기 Rust 바이너리(`server-rs/`)로 전면 재작성하여 메모리 점유·응답 지연·멀티코어 퀀트 연산 성능을 대폭 개선.
  - **100% 기존 API·DB·암호화 호환**: 기존 React 프론트엔드(`client/`) 수정 없이 68개 전 API 엔드포인트 계약 유지, 기존 `mighty_trade.db`(SQLite WAL `records` 테이블) 및 `ENCRYPTION_KEY`(Fernet AES-128-CBC + HMAC-SHA256) · RSA-3072 OAEP + AES-256-GCM 전송 암호화 100% 호환.
  - **초고속 퀀트 랩 엔진**: 11종 전략(스윙 7 + 단타 4), 12종 포트폴리오 이론(올웨더·60/40·1/N·리스크패리티·GEM·VAA·DAA·BAA·LAA·영구·HRP·섹터로테이션, 무매도 Buy-Only 포함), 7종 종목 발굴 스크리너, 2D 격자 최적화·워크포워드·몬테카를로를 `rayon` 멀티코어 병렬 처리로 구현하고 Python 골든 지표 픽스처와 `1e-6` 오차 이내 bit-for-bit 동등성 검증.
  - **6종 자동매매 봇 및 실시간 릴레이**: 스윙·분봉단타·리밸런싱·순환매·스마트적립·TradingView 웹훅 봇, 서킷브레이커·반자동 1클릭 승인·통합 관제 대시보드·텔레그램/디스코드/슬랙 알림·단일 인스턴스 비동기 스케줄러(`fs2` 파일 락) 및 유저당 1 WebSocket(`tokio-tungstenite`) → SSE 중계 허브 구현.
  - **배포 파이프라인 전환**: GitHub Actions에서 OCI VM 아키텍처(`x86_64` / `aarch64`)를 자동 감지해 `cargo-zigbuild`로 릴리즈 바이너리를 빌드·원자적 업로드하고 `systemd`(`mighty-trade-api.service`)로 무중단 전환.

## [0.1.4] - 2026-11-22

### Added
- **사용자 요청사항 접수 및 관리자 전용 수신함 시스템 (`MT-16`)**:
  - 모든 로그인 사용자가 상단바 `💬 요청사항` 버튼 및 모바일 `더보기 → 💬 요청사항 보내기`에서 기능 건의·오류 제보·전략/지표 추가·기타 문의를 접수하고, 본인이 보낸 요청의 진행 상태와 관리자 답변만 안전하게 열람(`GET/POST /api/users/me/requests`)할 수 있도록 추가.
  - 접수된 모든 요청사항은 **오직 관리자(`ADMIN_EMAILS`, `@admin_required`)만** 수신·열람·상태 변경(`접수 대기` / `검토 중` / `반영 완료` / `보류·종료`)·답변 작성·삭제(`GET/PATCH/DELETE /api/admin/requests`) 가능하며, 비관리자 접근은 `403 admin_only`로 원천 차단.
  - 새 요청 접수 시 관리자 상단 배지 카운트(`/api/admin/summary`)에 즉시 반영되고, 관리자 계정에 연결된 텔레그램·디스코드·슬랙 알림 채널로만 실시간 접수 알림 자동 발송.

## [0.1.3] - 2026-11-22

### Added
- **새 버전 자동 감지 및 취소 가능한 강제 새로고침 팝업 (`MT-15`)**:
  - 서버 `/api/health`(`Cache-Control: no-store`)를 주기적(60초)·탭 복귀(`visibilitychange`/`focus`)·청크 교체(`vite:preloadError`) 시 자동 점검하여 현재 웹 화면보다 높은 버전이 배포되면 안내 팝업(`VersionUpdateModal`) 표시.
  - **`[지금 새로고침]`**: 브라우저 CacheStorage 및 HTML 캐시를 우회(`cache: 'reload'` + 버전 쿼리 리플레이스 후 주소 정리)하여 최신 웹 번들을 강제 로딩.
  - **`[나중에 (취소)]`**: 입력 중인 작업을 방해받지 않도록 현재 세션에서 해당 버전 팝업을 닫고, 상단 브랜드 옆에 `🔄 vX.Y.Z 업데이트` 버튼을 띄워 원할 때 언제든 다시 열 수 있도록 지원.

## [0.1.2] - 2026-11-22

### Fixed
- **세션 만료 시 자동 로그인 화면 전환 (`MT-14`)**:
  - 오랜 시간 접속을 비워 인증 쿠키가 만료된 상태에서 API 요청·SSE 연결 종료·백그라운드 탭 복귀(`visibilitychange`/`focus`) 시 화면에 `unauthorized` 영문 오류를 띄우지 않고 즉시 로그인 화면(`/login`)으로 자동 전환되도록 개선.
  - 로그인 상태에서 거래 잠금 해제·모드 전환 시 단순 OTP 오입력(`401 invalid_otp`)은 로그아웃시키지 않고 한글 안내 메시지를 표시하도록 분리.
  - 재로그인·OTP 완료 후 원래 보던 메뉴 경로로 자동 복귀(`returnTo`) 지원.

## [0.1.1] - 2026-11-22

### Fixed
- **모바일 웹 반응형 UI 개선 (`MT-13`)**:
  - 모바일 바텀시트 모달(`새 자동매매 봇` 등)에서 상단 6종 봇 카테고리 탭이 스크롤 영역 압축으로 가려지던 문제 해결 및 2×3 터치 그리드 배치 적용.
  - 모달 내부 일반 텍스트 입력창(`종목 코드`, `이름` 등)의 너비·자간 및 `<select>` 다크 테마 스타일 통일.
  - 자동매매 상단 7종 카테고리 필터 탭 줄바꿈 적용(우측 잘림 해소), 모바일에서 통합 관제 패널(`OverviewPanel`) 기본 접힘 처리 및 통계 카드 한글 단어 단위 줄바꿈(`keep-all`) 개선.
  - 퀀트 랩 상단 실험 모드를 3×2 대칭 그리드로 정렬하고 관리자 헤더 새로고침 버튼 및 로그인 화면 세로 스크롤(`overflow-y: auto`) 개선.
- **배포 자동화 (`MT-12`)**: GitHub Actions 기반 OCI 실서버 자동 검증·배포 파이프라인(`.github/workflows/deploy.yml`) 추가.

## [0.1.0] - 2026-11-22

### Added
- **실시간 시세 · 쉬운 한글 차트 진단**: 국내(KRX)·미국(NASDAQ/NYSE) 실시간 호가·차트 중계(SSE), 보조지표 멀티 패널, 비전공자도 바로 이해할 수 있는 알고리즘 기반 현재 차트 상태 해설 및 전 구간 마우스오버 툴팁(`HoverTooltip`).
- **퀀트 랩 (전략 검증 · 종목 발굴)**:
  - 스윙 7종·단타 4종 전략 백테스트, 파라미터 격자 최적화, 워크포워드 검증, 몬테카를로 시뮬레이션.
  - 멀티 ETF 자산배분 포트폴리오 6종 리밸런싱 시뮬레이터 및 7종 퀀트 종목 발굴(스크리너) + 순환매 백테스터 (`MT-6`).
- **6종 자동매매 봇 (`autotrade`)**:
  - 스윙봇(`swing`), 분봉·당일청산 단타봇(`daytrade`), 자산배분 리밸런싱 봇(`rebalance`, 무매도 `Buy-Only` 추가입금 모드 포함 — `MT-7`), 종목발굴 연동 순환매 랭킹 봇(`rotation` — `MT-6`), 스마트 적립식 모으기 봇(`dca` — `MT-7`), 외부 신호 수신 웹훅 봇(`webhook`, TradingView 연동 — `MT-10`).
- **3단계 운용 모드 및 다중 안전장치**:
  - `모의(paper)` → `1클릭 승인 후 주문(semi)` (`MT-8`) → `실거래(live)` 단계별 전환 및 OTP 2단계 검증.
  - 공통 손절·목표 익절·트레일링 스톱 보호막 및 토스증권 `OCO` 조건주문 자동 부착 (`MT-3`).
  - 최대 허용 낙폭(MDD)·연속 손절·손절 후 쿨다운·일일 손실 한도 자동 서킷브레이커 (`MT-4`).
  - 국내·미국 대표 지수 기반 마켓 타이밍 신호등 필터 (`MT-5`).
- **실시간 알림 · 통합 관제 대시보드**:
  - 텔레그램·디스코드·슬랙 실시간 주문/체결/오류/킬스위치 알림 및 정규장 마감 일일 성적표 브리핑 (`MT-2`).
  - 모의/실전 분리 합산 자산 곡선, 중복 종목 경고, 신호가 대비 실체결 슬리피지(`bps`) 성적표 (`MT-9`).
