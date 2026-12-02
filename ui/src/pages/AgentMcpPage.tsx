import { useEffect, useRef, useState } from "react";
import {
  Bot,
  CheckCircle2,
  Cpu,
  Radio,
  Send,
  ShieldAlert,
  Sparkles,
  Terminal,
  Wrench,
  XCircle,
} from "lucide-react";
import type {
  AgentChatResponse,
  AgentInfo,
  McpInfo,
  PendingAgentAction,
} from "../types/api";
import { api } from "../lib/api";
import { Badge, Button, CodeBlock, Panel, PanelHeader } from "../components/ui";

interface ChatTurn {
  id: string;
  role: "user" | "assistant";
  text: string;
  agent?: string;
  tool_calls?: AgentChatResponse["tool_calls"];
  pending_approval?: PendingAgentAction | null;
  timestamp: string;
}

const QUICK_PROMPTS = [
  "Inspect SMART health and temperatures across all drives",
  "Summarize ZFS pool capacity, health, and encryption status",
  "Check active alerts and protocol security posture",
  "List RustFS S3 buckets and WebDAV shares",
  "Create dataset tank/ai-cache with lz4 compression",
  "Trigger an online scrub on tank",
];

export function AgentMcpPage({
  hostname,
  onNotify,
  onRefreshGlobal,
}: {
  hostname: string;
  onNotify: (
    tone: "info" | "success" | "warning" | "error",
    title: string,
    detail?: string
  ) => void;
  onRefreshGlobal: () => Promise<void>;
}) {
  const [agentInfo, setAgentInfo] = useState<AgentInfo | null>(null);
  const [mcpInfo, setMcpInfo] = useState<McpInfo | null>(null);
  const [selectedAgent, setSelectedAgent] = useState<string>("agy");
  const [input, setInput] = useState("");
  const [sending, setSending] = useState(false);
  const [snippetTab, setSnippetTab] = useState<"agy" | "claude" | "http">("agy");
  const [turns, setTurns] = useState<ChatTurn[]>([
    {
      id: "welcome",
      role: "assistant",
      agent: "clusternas-mcp",
      text: "ClusterNAS Agent Console ready. Ask me to inspect SMART drives, summarize ZFS pools, audit alerts, manage RustFS buckets, or run storage operations. Mutating actions always pause for your explicit approval.",
      timestamp: new Date().toISOString(),
    },
  ]);
  const endRef = useRef<HTMLDivElement | null>(null);

  const loadMeta = async () => {
    try {
      const [ai, mi] = await Promise.all([api.getAgentInfo(), api.getMcpInfo()]);
      setAgentInfo(ai);
      setMcpInfo(mi);
      setSelectedAgent(ai.selected_agent || "agy");
    } catch (e) {
      onNotify("error", "Failed to load Agent & MCP info", String(e));
    }
  };

  useEffect(() => {
    void loadMeta();
  }, []);

  useEffect(() => {
    endRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [turns]);

  const handleSelectAgent = async (id: string) => {
    setSelectedAgent(id);
    try {
      await api.selectAgent(id);
      onNotify("success", `Active agent set to ${id}`);
      await loadMeta();
    } catch (e) {
      onNotify("error", "Failed to switch agent", String(e));
    }
  };

  const sendMessage = async (msg: string, approveActionId?: string) => {
    const trimmed = msg.trim();
    if (!trimmed && !approveActionId) return;

    if (!approveActionId) {
      setTurns((prev) => [
        ...prev,
        {
          id: `u-${Date.now()}`,
          role: "user",
          text: trimmed,
          timestamp: new Date().toISOString(),
        },
      ]);
      setInput("");
    }

    setSending(true);
    try {
      const res = await api.agentChat({
        message: trimmed || "Approve pending action",
        agent: selectedAgent,
        approve_action_id: approveActionId ?? null,
      });
      setTurns((prev) => [
        ...prev.map((t) =>
          approveActionId && t.pending_approval?.id === approveActionId
            ? { ...t, pending_approval: null }
            : t
        ),
        {
          id: `a-${Date.now()}`,
          role: "assistant",
          agent: res.agent_used,
          text: res.reply,
          tool_calls: res.tool_calls,
          pending_approval: res.pending_approval,
          timestamp: res.timestamp,
        },
      ]);
      if (approveActionId) {
        await onRefreshGlobal();
      }
    } catch (e) {
      onNotify("error", "Agent execution failed", String(e));
    } finally {
      setSending(false);
    }
  };

  const rejectPending = (actionId: string) => {
    setTurns((prev) => [
      ...prev.map((t) =>
        t.pending_approval?.id === actionId
          ? { ...t, pending_approval: null }
          : t
      ),
      {
        id: `r-${Date.now()}`,
        role: "assistant",
        agent: selectedAgent,
        text: "Action rejected by operator. No system changes were made.",
        timestamp: new Date().toISOString(),
      },
    ]);
  };

  const mcpUrl = mcpInfo?.endpoint || `https://${hostname || "vault"}:8443/mcp`;
  const stdioBin = mcpInfo?.stdio_bin || "/usr/local/bin/clusternas-mcp";

  const snippetMap: Record<"agy" | "claude" | "http", string> = {
    agy: JSON.stringify(
      {
        mcpServers: {
          clusternas: {
            command: stdioBin,
            args: [
              "--url",
              mcpUrl,
              "--token-file",
              "/usr/local/etc/clusternas/mcp.token",
              "--insecure",
            ],
          },
        },
      },
      null,
      2
    ),
    claude: `claude mcp add clusternas -- ${stdioBin} --url ${mcpUrl} --token-file /usr/local/etc/clusternas/mcp.token --insecure`,
    http: `# Streamable HTTP MCP Endpoint (JSON-RPC 2.0)
curl -sk -X POST ${mcpUrl} \\
  -H "Content-Type: application/json" \\
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'

# Real-time Alert Subscription (SSE)
curl -skN ${mcpUrl}/sse`,
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-slate-100 tracking-tight">
            Built-In AI Agent & MCP Server
          </h1>
          <p className="text-xs text-slate-400">
            Agentic-first FreeBSD NAS console wired directly to ClusterNAS MCP tools, telemetry resources, and alert streams
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Badge tone="emerald">
            <Radio className="w-3 h-3 mr-1 inline" />
            MCP Active · {mcpInfo?.tools.length ?? 14} Tools · {mcpInfo?.resources.length ?? 6} Resources
          </Badge>
          <Badge tone="cyan">
            {mcpInfo?.active_subscribers ?? 0} Alert Subscribers
          </Badge>
        </div>
      </div>

      <div className="grid grid-cols-1 xl:grid-cols-12 gap-5">
        {/* Left: Built-in Agent Console */}
        <div className="xl:col-span-7 flex flex-col gap-4">
          <Panel className="flex flex-col h-[640px]">
            <PanelHeader
              title="ClusterNAS Agent Console"
              subtitle="Read-only telemetry runs immediately · Mutating actions require human approval"
              icon={<Bot className="w-4 h-4 text-cyan-400" />}
              action={
                <div className="flex items-center gap-1.5">
                  <span className="text-[11px] text-slate-500">Agent:</span>
                  <select
                    value={selectedAgent}
                    onChange={(e) => void handleSelectAgent(e.target.value)}
                    className="bg-[#0a0f17] border border-[#223044] rounded px-2 py-1 text-xs font-mono text-cyan-300 focus:outline-none focus:border-cyan-500"
                  >
                    <option value="clusternas-builtin">clusternas-builtin (MCP)</option>
                    {(agentInfo?.installed_agents ?? []).map((a) => (
                      <option key={a.id} value={a.id}>
                        {a.display_name} {a.installed ? "✓" : "(not installed)"}
                      </option>
                    ))}
                  </select>
                </div>
              }
            />

            {/* Quick Prompt Chips */}
            <div className="px-4 py-2.5 border-b border-[#1b2432] flex flex-wrap gap-1.5 bg-[#0a0e14]">
              {QUICK_PROMPTS.map((qp) => (
                <button
                  key={qp}
                  disabled={sending}
                  onClick={() => void sendMessage(qp)}
                  className="text-[11px] px-2.5 py-1 rounded bg-[#131b27] hover:bg-[#1a2536] border border-[#223044] text-slate-300 hover:text-cyan-200 transition-colors"
                >
                  <Sparkles className="w-3 h-3 inline mr-1 text-cyan-400" />
                  {qp}
                </button>
              ))}
            </div>

            {/* Conversation Stream */}
            <div className="flex-1 overflow-y-auto p-4 space-y-3.5">
              {turns.map((t) => (
                <div
                  key={t.id}
                  className={`flex flex-col ${
                    t.role === "user" ? "items-end" : "items-start"
                  }`}
                >
                  <div
                    className={`max-w-[92%] rounded-lg px-3.5 py-2.5 text-xs leading-relaxed border ${
                      t.role === "user"
                        ? "bg-cyan-500/12 border-cyan-500/30 text-cyan-100"
                        : "bg-[#111722] border-[#1f2a3a] text-slate-200"
                    }`}
                  >
                    <div className="flex items-center gap-2 mb-1 text-[10px] font-mono text-slate-500 uppercase">
                      <span>{t.role === "user" ? "Operator" : t.agent || "Agent"}</span>
                      <span>·</span>
                      <span>{new Date(t.timestamp).toLocaleTimeString()}</span>
                    </div>
                    <div className="whitespace-pre-wrap font-sans">{t.text}</div>

                    {t.tool_calls && t.tool_calls.length > 0 && (
                      <div className="mt-2.5 pt-2 border-t border-[#1e293b] space-y-1.5">
                        {t.tool_calls.map((tc, i) => (
                          <div
                            key={`${tc.tool}-${i}`}
                            className="flex items-start gap-2 text-[11px] font-mono bg-[#090d14] border border-[#1b2535] rounded px-2.5 py-1.5"
                          >
                            <Wrench className="w-3.5 h-3.5 text-cyan-400 shrink-0 mt-0.5" />
                            <div className="min-w-0 flex-1">
                              <span className="text-cyan-300">{tc.tool}</span>{" "}
                              <Badge tone={tc.status === "ok" ? "emerald" : "amber"}>
                                {tc.status}
                              </Badge>
                              <div className="text-slate-400 truncate mt-0.5">
                                {tc.summary}
                              </div>
                            </div>
                          </div>
                        ))}
                      </div>
                    )}

                    {t.pending_approval && (
                      <div className="mt-3 p-3 rounded border border-amber-500/40 bg-amber-500/10 space-y-2">
                        <div className="flex items-center gap-2 text-amber-300 font-semibold text-xs">
                          <ShieldAlert className="w-4 h-4" />
                          Approval Required ({t.pending_approval.risk})
                        </div>
                        <div className="text-xs text-slate-200">
                          {t.pending_approval.description}
                        </div>
                        <pre className="text-[11px] font-mono bg-[#080c12] p-2 rounded border border-[#1e293b] overflow-x-auto text-slate-300">
                          {JSON.stringify(
                            {
                              tool: t.pending_approval.tool,
                              arguments: t.pending_approval.arguments,
                            },
                            null,
                            2
                          )}
                        </pre>
                        <div className="flex items-center gap-2">
                          <Button
                            variant="primary"
                            size="sm"
                            disabled={sending}
                            onClick={() =>
                              void sendMessage(
                                `Approve ${t.pending_approval!.tool}`,
                                t.pending_approval!.id
                              )
                            }
                          >
                            <CheckCircle2 className="w-3.5 h-3.5 mr-1" />
                            Approve & Execute
                          </Button>
                          <Button
                            variant="danger"
                            size="sm"
                            disabled={sending}
                            onClick={() => rejectPending(t.pending_approval!.id)}
                          >
                            <XCircle className="w-3.5 h-3.5 mr-1" />
                            Reject
                          </Button>
                        </div>
                      </div>
                    )}
                  </div>
                </div>
              ))}
              <div ref={endRef} />
            </div>

            {/* Prompt Input */}
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void sendMessage(input);
              }}
              className="p-3 border-t border-[#1b2432] bg-[#0b1018] flex items-center gap-2"
            >
              <input
                type="text"
                value={input}
                onChange={(e) => setInput(e.target.value)}
                placeholder="Ask ClusterNAS Agent (e.g., 'Check SMART temps', 'Create dataset tank/models', 'List S3 buckets')..."
                className="flex-1 bg-[#080b10] border border-[#223044] rounded px-3 py-2 text-xs text-slate-100 placeholder:text-slate-500 focus:outline-none focus:border-cyan-500"
              />
              <Button type="submit" variant="primary" disabled={sending || !input.trim()}>
                <Send className="w-3.5 h-3.5 mr-1.5" />
                {sending ? "Running..." : "Send"}
              </Button>
            </form>
          </Panel>
        </div>

        {/* Right: MCP Hub & Installed Agents */}
        <div className="xl:col-span-5 space-y-4">
          <Panel>
            <PanelHeader
              title="Detected Local Agents"
              subtitle="Installed via ClusterNAS one-file BSD installer"
              icon={<Cpu className="w-4 h-4 text-emerald-400" />}
            />
            <div className="p-4 space-y-2">
              {(agentInfo?.installed_agents ?? []).map((a) => (
                <div
                  key={a.id}
                  className="flex items-center justify-between gap-2 px-3 py-2 rounded bg-[#0a0f17] border border-[#1b2432]"
                >
                  <div className="min-w-0">
                    <div className="text-xs font-medium text-slate-100 flex items-center gap-2">
                      {a.display_name}
                      {a.installed ? (
                        <Badge tone="emerald">INSTALLED</Badge>
                      ) : (
                        <Badge tone="neutral">AVAILABLE</Badge>
                      )}
                    </div>
                    <div className="text-[11px] font-mono text-slate-500 truncate mt-0.5">
                      {a.installed ? a.version || a.binary : a.install_hint}
                    </div>
                  </div>
                  <Button
                    size="sm"
                    variant={selectedAgent === a.id ? "primary" : "ghost"}
                    onClick={() => void handleSelectAgent(a.id)}
                  >
                    {selectedAgent === a.id ? "Active" : "Select"}
                  </Button>
                </div>
              ))}
            </div>
          </Panel>

          <Panel>
            <PanelHeader
              title="MCP Connection Snippets"
              subtitle="Connect agy, Claude Code, Codex, Cursor, or monitoring pipelines"
              icon={<Terminal className="w-4 h-4 text-cyan-400" />}
              action={
                <div className="flex gap-1">
                  {(["agy", "claude", "http"] as const).map((k) => (
                    <button
                      key={k}
                      onClick={() => setSnippetTab(k)}
                      className={`px-2 py-0.5 text-[11px] font-mono rounded ${
                        snippetTab === k
                          ? "bg-cyan-500/20 text-cyan-300 border border-cyan-500/40"
                          : "text-slate-400 hover:text-slate-200"
                      }`}
                    >
                      {k}
                    </button>
                  ))}
                </div>
              }
            />
            <div className="p-4">
              <CodeBlock code={snippetMap[snippetTab]} />
            </div>
          </Panel>

          <Panel>
            <PanelHeader
              title="Exposed MCP Tools & Resources"
              subtitle="Live JSON-RPC 2.0 capabilities"
              icon={<Wrench className="w-4 h-4 text-amber-400" />}
            />
            <div className="p-4 space-y-3 max-h-72 overflow-y-auto">
              <div>
                <div className="text-[10px] font-mono uppercase tracking-wider text-slate-500 mb-1.5">
                  Resources (Subscribable)
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {(mcpInfo?.resources ?? []).map((r) => (
                    <span
                      key={r.uri}
                      className="text-[11px] font-mono px-2 py-0.5 rounded bg-emerald-500/10 border border-emerald-500/30 text-emerald-300"
                    >
                      {r.uri}
                    </span>
                  ))}
                </div>
              </div>
              <div>
                <div className="text-[10px] font-mono uppercase tracking-wider text-slate-500 mb-1.5">
                  Tools ({mcpInfo?.tools.length ?? 0})
                </div>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-1.5">
                  {(mcpInfo?.tools ?? []).map((t) => (
                    <div
                      key={t.name}
                      className="px-2.5 py-1.5 rounded bg-[#0a0f17] border border-[#1b2432]"
                    >
                      <div className="text-[11px] font-mono text-cyan-300">
                        {t.name}
                      </div>
                      <div className="text-[10px] text-slate-500 truncate">
                        {t.description}
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            </div>
          </Panel>
        </div>
      </div>
    </div>
  );
}
