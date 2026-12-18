import { PlugIcon } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useAppI18n } from "../i18n.js";
import type { AgentState, ConnectionStatus, DocState, ServerMeta } from "../store/types.js";
import { steadyStep, strongestActivity, type AgentActivity } from "../utils/agent-timing.js";
import { formatAddresses, formatAge, formatClientName } from "../utils/disambiguate.js";
import { useDelayedFlag } from "./hooks.js";
import { cx, FOCUS_RING, Popover } from "./ui.js";

/** The shown activity, held steady by {@link steadyStep}: no flicker from short tool calls. */
function useSteadyActivity(raw: AgentActivity): AgentActivity {
  const [shown, setShown] = useState<AgentActivity>(() => (raw === "reading" ? "idle" : raw));
  const shownRef = useRef(shown);
  const shownSince = useRef(Date.now());
  const rawRef = useRef(raw);
  const rawSince = useRef(Date.now());

  useEffect(() => {
    if (rawRef.current !== raw) {
      rawRef.current = raw;
      rawSince.current = Date.now();
    }
    let timer: number | undefined;
    const run = () => {
      const step = steadyStep({
        shown: shownRef.current,
        shownSince: shownSince.current,
        raw: rawRef.current,
        rawSince: rawSince.current,
        now: Date.now(),
      });
      if (step.shown !== shownRef.current) {
        shownRef.current = step.shown;
        shownSince.current = Date.now();
        setShown(step.shown);
      }
      if (step.recheckInMs !== null) {
        timer = window.setTimeout(run, step.recheckInMs);
      }
    };
    run();
    return () => window.clearTimeout(timer);
  }, [raw]);

  return shown;
}

const STATE_WORDS: Readonly<Record<string, string>> = {
  editing: "Editing",
  reading: "Reading",
  idle: "Idle",
};

function AgentDot({ activity, className }: { readonly activity: string; readonly className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={cx(
        "size-2 shrink-0 rounded-full",
        activity === "editing" && "bg-primary animate-ring-pulse",
        activity === "reading" && "bg-primary animate-breathe",
        activity !== "editing" && activity !== "reading" && "bg-fidelity-exact-fg",
        className,
      )}
    />
  );
}

interface AgentPillProps {
  readonly agents: readonly AgentState[];
  readonly docs: Readonly<Record<string, DocState>>;
  readonly activeDocId: string | null;
  readonly connection: ConnectionStatus;
  readonly server: ServerMeta | null;
  readonly onOpenConnect: () => void;
  readonly onActivateDoc: (docId: string) => void;
}

/**
 * The pill that sums up the connected agents: none, idle, reading or editing, with the agent's
 * name. It is quiet at rest; only editing fills it with the agent color.
 */
export function AgentPill({
  agents,
  docs,
  activeDocId,
  connection,
  server,
  onOpenConnect,
  onActivateDoc,
}: AgentPillProps) {
  const { t } = useAppI18n();
  const [open, setOpen] = useState(false);
  const raw = strongestActivity(agents.map((agent) => agent.state));
  const activity = useSteadyActivity(raw);
  const reconnecting = useDelayedFlag(connection === "reconnecting", 2000);

  const primary =
    agents.find((agent) => agent.state === activity) ?? agents[0] ?? null;
  const name = formatClientName(primary?.client_name);
  const inState = Math.max(1, agents.filter((agent) => agent.state === activity).length);
  const busy = activity === "editing" || activity === "reading";
  const elsewhere =
    busy && primary?.doc_id && primary.doc_id !== activeDocId ? docs[primary.doc_id]?.name ?? null : null;

  const stateWord = (state: string): string => {
    if (state === "editing") return t("app.agent.state.editing");
    if (state === "reading") return t("app.agent.state.reading");
    if (state === "idle") return t("app.agent.state.idle");
    return STATE_WORDS[state] ?? state;
  };

  const activityWord = activity === "editing" || activity === "reading" ? stateWord(activity).toLowerCase() : activity;

  let label: string;
  if (reconnecting) {
    label = t("app.agent.reconnecting");
  } else if (activity === "none" || primary === null) {
    label = t("app.agent.connect");
  } else if (busy) {
    label =
      inState > 1
        ? t("app.agent.multiBusy", { count: inState, activity: activityWord })
        : t("app.agent.singleBusy", { name, activity: activityWord });
  } else {
    label = agents.length > 1 ? `${name} +${String(agents.length - 1)}` : name;
  }
  const fullLabel = elsewhere && !reconnecting ? `${label} · ${elsewhere}` : label;

  const tone = reconnecting
    ? "border-border text-muted-foreground"
    : activity === "editing"
      ? "border-agent-line bg-agent-soft text-foreground"
      : activity === "reading"
        ? "border-border text-foreground hover:bg-accent"
        : activity === "idle"
          ? "border-border text-muted-foreground hover:bg-accent hover:text-foreground"
          : "border-transparent text-muted-foreground hover:bg-accent hover:text-foreground";

  const selection = activeDocId ? docs[activeDocId]?.selection ?? null : null;
  const pointedAt = selection && selection.addresses.length > 0 ? formatAddresses(selection.addresses) : null;

  const trigger = (
    <button
      type="button"
      data-testid="agent-pill"
      data-activity={reconnecting ? "reconnecting" : activity}
      aria-label={fullLabel}
      aria-haspopup="dialog"
      aria-expanded={open}
      title={fullLabel}
      className={cx(
        "inline-flex h-8 max-w-64 items-center justify-center gap-2 rounded-full border text-sm transition-[background-color,border-color,color] duration-200 max-md:size-10 md:px-3",
        tone,
        FOCUS_RING,
      )}
    >
      {reconnecting ? (
        <span aria-hidden="true" className="size-2 shrink-0 rounded-full bg-muted-foreground animate-breathe" />
      ) : activity === "none" ? (
        <PlugIcon className="size-4 shrink-0" aria-hidden="true" />
      ) : (
        <AgentDot activity={activity} />
      )}
      <span className="hidden min-w-0 truncate md:inline">
        {label}
        {elsewhere && !reconnecting ? <span className="text-muted-foreground"> · {elsewhere}</span> : null}
      </span>
    </button>
  );

  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        if (next && agents.length === 0 && connection === "connected") {
          onOpenConnect();
          return;
        }
        setOpen(next);
      }}
      trigger={trigger}
      label={t("app.agent.agents")}
      className="w-80 p-2"
    >
      <div className="flex items-center justify-between px-2 pb-1 pt-1.5">
        <h2 className="text-sm font-semibold">{t("app.agent.agents")}</h2>
        <span className="text-xs tabular-nums text-muted-foreground">
          {t("app.agent.connectedCount", { count: agents.length })}
        </span>
      </div>
      {agents.length === 0 ? (
        <p className="px-2 py-2 text-xs text-muted-foreground">
          {t("app.agent.emptyBody")}
        </p>
      ) : (
        <ul className="space-y-0.5">
          {agents.map((agent) => {
            const docName = agent.doc_id ? docs[agent.doc_id]?.name ?? null : null;
            return (
              <li key={agent.agent_id} className="flex items-start gap-2.5 rounded-lg px-2 py-2">
                <AgentDot activity={agent.state} className="mt-1.5" />
                <div className="min-w-0 flex-1">
                  <div className="flex items-baseline justify-between gap-2">
                    <span className="truncate text-sm font-medium text-foreground">
                      {formatClientName(agent.client_name)}
                    </span>
                    <span className="shrink-0 text-[11px] tabular-nums text-muted-foreground">
                      {formatAge(agent.updated_at)}
                    </span>
                  </div>
                  <div className="mt-0.5 flex min-w-0 items-center gap-1 text-xs text-muted-foreground">
                    <span className="shrink-0">{stateWord(agent.state)}</span>
                    {agent.action ? <span className="truncate">· {agent.action}</span> : null}
                    {docName && agent.doc_id ? (
                      <>
                        <span aria-hidden="true">·</span>
                        <button
                          type="button"
                          onClick={() => {
                            if (agent.doc_id) {
                              onActivateDoc(agent.doc_id);
                            }
                            setOpen(false);
                          }}
                          className={cx(
                            "min-w-0 truncate rounded text-foreground underline-offset-2 hover:underline",
                            FOCUS_RING,
                          )}
                        >
                          {docName}
                        </button>
                      </>
                    ) : null}
                  </div>
                </div>
              </li>
            );
          })}
        </ul>
      )}
      {pointedAt ? (
        <p className="mx-2 mt-1 border-t border-border pt-2 text-xs text-muted-foreground">
          {t("app.agent.youPointAt", { address: pointedAt })}
        </p>
      ) : null}
      <div className="mt-1 flex items-center justify-between gap-2 border-t border-border px-2 pb-1 pt-2">
        <span className="min-w-0 truncate text-[11px] text-muted-foreground">
          {server ? `foffice ${server.version} · ${server.base_url.replace(/^https?:\/\//, "")}` : "foffice"}
        </span>
        <button
          type="button"
          onClick={() => {
            setOpen(false);
            onOpenConnect();
          }}
          className={cx(
            "shrink-0 rounded-md px-2 py-1 text-xs font-medium text-foreground transition-colors hover:bg-accent",
            FOCUS_RING,
          )}
        >
          {t("app.agent.connectAnother")}
        </button>
      </div>
    </Popover>
  );
}
