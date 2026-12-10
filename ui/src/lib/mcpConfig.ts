import type { TlsStatusPayload } from './api/types.ts';

export type McpClientId = 'claude-code' | 'cursor' | 'claude-desktop' | 'http';
export type ClaudeDesktopTransport = 'remote' | 'stdio';

export const AI_NO_PHI_SCOPES: readonly string[] = [
  'report.production',
  'report.financial',
];

export const AI_FULL_READONLY_SCOPES: readonly string[] = [
  'patient.view',
  'schedule.view',
  'chart.view',
  'note.view',
  'money.view_ledger',
  'claim.view',
  'report.production',
  'report.financial',
  'setup.catalog',
];

const PHI_SCOPES: ReadonlySet<string> = new Set([
  'patient.view',
  'patient.edit',
  'patient.merge',
  'schedule.view',
  'schedule.book',
  'schedule.flow',
  'chart.view_summary',
  'chart.view',
  'chart.record',
  'chart.complete',
  'chart.correct_own',
  'chart.correct_any',
  'plan.write',
  'note.view',
  'note.write',
  'note.sign',
  'money.view_ledger',
  'money.charge',
  'money.receive',
  'money.adjust',
  'money.reverse_own',
  'money.reverse_any',
  'money.refund',
  'claim.view',
  'claim.prepare',
  'claim.adjudicate',
  'claim.post_payment',
  'phi.view_identifiers',
  'phi.export',
  'security.audit_view',
  'breakglass.use',
  'breakglass.review',
]);

export type McpEndpointInfo = {
  url: string;
  encrypted: boolean;
  isLanOrLocal: boolean;
  plainHttpWarning: boolean;
};

export type McpConfigSnippet = {
  title: string;
  fileHint: string;
  snippet: string;
};

function parseHostname(url: string): string {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return '';
  }
}

function isPrivateIpv4(host: string): boolean {
  const parts = host.split('.');
  if (parts.length !== 4) return false;
  const nums = parts.map((part) => Number(part));
  if (nums.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) return false;
  const [a, b] = nums;
  if (a === 10 || a === 127) return true;
  if (a === 192 && b === 168) return true;
  if (a === 172 && b >= 16 && b <= 31) return true;
  return false;
}

export function isLoopbackHost(url: string): boolean {
  const host = parseHostname(url);
  return host === 'localhost' || host === '127.0.0.1' || host === '[::1]' || host === '::1';
}

export function isLanOrLocalUrl(url: string): boolean {
  const host = parseHostname(url);
  if (host === '') return false;
  if (isLoopbackHost(url)) return true;
  if (host.endsWith('.local') || host.includes('.lan.')) return true;
  if (host.startsWith('fc') || host.startsWith('fd')) return true;
  return isPrivateIpv4(host);
}

export function resolveMcpEndpoint(
  origin: string,
  tls: TlsStatusPayload | null,
): McpEndpointInfo {
  const tlsHost = tls !== null && tls.enabled && tls.self_check_ok ? tls.hostname?.trim() ?? '' : '';
  const base = tlsHost !== '' ? `https://${tlsHost}` : origin.replace(/\/+$/, '');
  const url = `${base}/mcp`;
  const encrypted = url.startsWith('https://');
  return {
    url,
    encrypted,
    isLanOrLocal: isLanOrLocalUrl(url),
    plainHttpWarning: !encrypted,
  };
}

export function scopesIncludePhi(scopes: readonly string[]): boolean {
  return scopes.some((scope) => PHI_SCOPES.has(scope));
}

export function buildMcpSnippet(
  client: McpClientId,
  url: string,
  token: string,
  desktopTransport: ClaudeDesktopTransport = 'remote',
): McpConfigSnippet {
  if (client === 'claude-code') {
    return {
      title: 'Claude Code',
      fileHint: 'Run in your terminal',
      snippet: `claude mcp add --transport http prakari ${url} --header "Authorization: Bearer ${token}"`,
    };
  }
  if (client === 'cursor') {
    return {
      title: 'Cursor',
      fileHint: '.cursor/mcp.json (or ~/.cursor/mcp.json)',
      snippet: JSON.stringify(
        {
          mcpServers: {
            prakari: {
              url,
              headers: {
                Authorization: `Bearer ${token}`,
              },
            },
          },
        },
        null,
        2,
      ),
    };
  }
  if (client === 'claude-desktop') {
    if (desktopTransport === 'stdio') {
      return {
        title: 'Claude Desktop',
        fileHint: 'claude_desktop_config.json (local prakari-admin binary)',
        snippet: JSON.stringify(
          {
            mcpServers: {
              prakari: {
                command: 'prakari-admin',
                args: ['mcp-stdio', '--url', url],
                env: {
                  PRAKARI_MCP_TOKEN: token,
                },
              },
            },
          },
          null,
          2,
        ),
      };
    }
    const remoteArgs = ['-y', 'mcp-remote', url, '--header', `Authorization: Bearer ${token}`];
    if (!url.startsWith('https://') && !isLoopbackHost(url)) {
      remoteArgs.push('--allow-http');
    }
    return {
      title: 'Claude Desktop',
      fileHint: 'claude_desktop_config.json (zero-install bridge)',
      snippet: JSON.stringify(
        {
          mcpServers: {
            prakari: {
              command: 'npx',
              args: remoteArgs,
            },
          },
        },
        null,
        2,
      ),
    };
  }
  return {
    title: 'HTTP / Other',
    fileHint: 'Streamable HTTP (Windsurf, VS Code, local LLM hosts)',
    snippet: `URL: ${url}\nHeader: Authorization: Bearer ${token}`,
  };
}

export async function copyText(text: string): Promise<'copied' | 'failed'> {
  if (typeof navigator !== 'undefined' && navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
    try {
      await navigator.clipboard.writeText(text);
      return 'copied';
    } catch {
      // Plain-HTTP LAN contexts disallow navigator.clipboard; fall back to textarea copy.
    }
  }
  if (typeof document === 'undefined' || !document.body) return 'failed';
  const area = document.createElement('textarea');
  area.value = text;
  area.readOnly = true;
  area.style.position = 'fixed';
  area.style.left = '-9999px';
  document.body.appendChild(area);
  area.select();
  let ok = false;
  try {
    ok = document.execCommand('copy');
  } catch {
    ok = false;
  } finally {
    document.body.removeChild(area);
  }
  return ok ? 'copied' : 'failed';
}
