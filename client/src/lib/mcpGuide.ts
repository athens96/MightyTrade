import type { McpScope } from '../api/mcp'

export type McpClientKind = 'claude' | 'chatgpt' | 'gemini'

export const MCP_SCOPE_META: { id: McpScope; label: string; desc: string }[] = [
  {
    id: 'read',
    label: '🔍 리서치 · 백테스트 · 조회 (필수)',
    desc: '시세·리서치·스크리너·백테스트·전략 토너먼트·포트폴리오·6-Gate 검열·봇 현황 읽기 전용 호출',
  },
  {
    id: 'paper',
    label: '🧪 모의 봇 생성 (paper)',
    desc: 'AI가 검증한 전략으로 안전한 모의(paper) 봇을 꺼진 상태로 자동 생성 (실거래 전환 불가)',
  },
  {
    id: 'semi_propose',
    label: '✋ 반자동 주문 제안 (semi_propose)',
    desc: '반자동(semi) 봇에 승인 대기 주문 제안만 등록 (실제 전송은 사용자가 웹·텔레그램 OTP로 최종 승인)',
  },
]

export const MCP_CLIENT_GUIDES: Record<McpClientKind, { title: string; steps: string[] }> = {
  claude: {
    title: 'Claude Desktop / Claude Code',
    steps: [
      '위에서 필요한 스코프를 선택해 MCP 토큰을 발급받습니다.',
      'Claude Desktop 설정 파일(claude_desktop_config.json) 또는 Claude Code의 MCP 설정에 아래 JSON을 붙여넣습니다.',
      'Claude를 재시작한 뒤 "삼성전자 전 전략 토너먼트 돌려서 6-Gate 통과한 전략 알려줘"처럼 자연어로 질문합니다.',
    ],
  },
  chatgpt: {
    title: 'ChatGPT (MCP 커넥터)',
    steps: [
      'ChatGPT 설정 → 커넥터(Connectors / Developer Mode) → 새 MCP 서버 추가를 엽니다.',
      '서버 URL에 아래 Endpoint를, 인증(Bearer Token) 칸에 발급받은 토큰을 입력합니다.',
      '연결 후 채팅창에서 MightyTrade 도구를 켜고 종목 분석·백테스트·모의 봇 생성을 요청합니다.',
    ],
  },
  gemini: {
    title: 'Gemini / Antigravity',
    steps: [
      'Antigravity 또는 Gemini CLI의 mcp_config.json에 아래 설정 블록을 추가합니다.',
      'Authorization 헤더의 토큰을 방금 발급받은 값으로 교체하고 저장합니다.',
      '이제 대화에서 "반도체 대표주 5개 스크리닝하고 래리 윌리엄스 변동성 돌파 검증해줘"를 바로 실행할 수 있습니다.',
    ],
  },
}

export function mcpEndpointUrl(origin: string): string {
  const clean = origin.replace(/\/+$/, '')
  return `${clean}/api/mcp`
}

export function buildMcpClientConfig(
  client: McpClientKind,
  origin: string,
  token?: string | null,
): string {
  const url = mcpEndpointUrl(origin)
  const tok = token && token.trim() ? token.trim() : '<발급받은_MCP_토큰>'
  if (client === 'chatgpt') {
    return JSON.stringify(
      {
        name: 'MightyTrade AI Quant Desk',
        transport: 'streamable-http',
        url,
        auth: {
          type: 'bearer',
          token: tok,
        },
      },
      null,
      2,
    )
  }
  return JSON.stringify(
    {
      mcpServers: {
        mightytrade: {
          url,
          headers: {
            Authorization: `Bearer ${tok}`,
          },
        },
      },
    },
    null,
    2,
  )
}

export function scopeLabel(scope: McpScope): string {
  if (scope === 'read') return '조회·분석'
  if (scope === 'paper') return '모의봇 생성'
  return '반자동 제안'
}
