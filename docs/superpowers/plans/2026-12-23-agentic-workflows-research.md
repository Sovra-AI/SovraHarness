# Agentic workflows research

Date: 2026-12-23. Baseline: Sovra `main` at `4442c3f2` (0.62.0). This is the
evidence behind the [agentic workflows plan](2026-12-23-agentic-workflows-plan.md).
It is a dated record. Sources were read on that day; versions, drafts and
advisories will move. Recheck anything here before repeating it as current.

## How this was gathered

- A multi-agent research run split the question into five angles, fetched 26
  sources, extracted 130 claims, and put the 25 most important through three
  independent attempts to refute each. 24 were confirmed and 1 was refuted.
  Those 25 covered durable execution, sandboxed code and pause-and-resume
  protocols only.
- Claims from the same sources on security, undo, approval fatigue and
  regulation were then checked by two follow-up agents that fetched each
  source and tried to show the claim wrong or overstated. Their corrections
  are recorded here.
- Two more agents researched building for non-technical people, self-building
  systems, deployment and home automation.
- Three agents read Sovra's own code at the baseline commit. Nothing was built
  or run for that reading.

Confidence: **High** means the primary text was read on the day. **Medium**
means an abstract, a summary, a secondary source, or well-known text not
fetched again. **Low** means a single weak source. "Not confirmed" items are
listed [at the end](#not-confirmed) and are not used as evidence in the plan.

## What Sovra has today

Read from source at the baseline commit.

| Area | Finding | Where |
| --- | --- | --- |
| Workflows | No workflow type, step graph or general journal. No `saga`, `compensation` or `webhook` code. | Search of `crates/` |
| Skills | Three kinds: `Action`, `Workspace`, `Procedure`. A procedure is prompt text. An imported `SKILL.md` always becomes a procedure, and its files are data, never run. | `crates/sovra-core/src/skills.rs`, `crates/sovra-skills/src/format.rs` |
| Schedules | A task does one thing: a fixed message, search then send, a team turn, or a prompt. Limits: 100 tasks, 200 runs kept. Runs in progress fail after a restart; waiting retries survive. Skills that need approval cannot finish unattended. | `crates/sovra-core/src/schedules.rs`, `crates/sovra-runtime/src/schedules.rs`, [Schedules](../../schedules.md) |
| Durable queue | Memory ingestion uses leased jobs with attempts, `retry_at` and recovery of abandoned leases, in store transactions. | `crates/sovra-store-surreal/src/ingestion.rs` |
| Helper loop | Step caps of 25 for a helper and 10 for a team member, a three-failure breaker, a limit of three identical calls, and a `before_tool_callback` on every loop. Tool calls have no retry budget. Sessions are in memory. | `crates/sovra-core/src/work.rs`, `crates/sovra-adk/src/work_log.rs` |
| Teams | Up to 3 members, 3 rounds, 8 replies, sharing a transcript under a Conductor. Output streams as AG-UI events. | `crates/sovra-core/src/teams.rs`, `crates/sovra-core/src/agui.rs` |
| Coding agents | Outside agents run as ACP child processes and message each other through a private local MCP server. A2A is recorded as not used inside one computer. A change-making step is recorded as it starts; after a restart a person presses **Carry on**. | [Coding sessions and agents](../../coding-agents.md), `crates/sovra-core/src/code/unfinished.rs` |
| MCP | Client over Streamable HTTP and local programs. Tools reach chat with no approval per call. No sampling or elicitation. | `crates/sovra-core/src/mcp.rs`, [MCP servers](../../connected-services.md) |
| Approvals | At least five separate decision types: chat terminal, coding agent, GitHub, screens, messaging. Each waits on an in-memory channel. Google and Microsoft writes rely on typed operations and prompt text. | `crates/sovra-core/src/terminal/mod.rs`, `code/permissions.rs`, `github/approval.rs`, `screens.rs`, `communications.rs` |
| Sealed box | Imports are `log`, `mining`, `take_reply`, and `fetch` when hosts are declared. No WASI. A fresh copy per call; fuel, 45 seconds, 64 MiB. HTTPS to exact hosts, private and loopback addresses refused, 8 requests per call. Code is allowed by package hash. | `crates/sovra-wasm/src/lib.rs`, `crates/sovra-core/src/plugins/code.rs`, [sandbox](../../wasm-plugin-sandbox.md) |
| Untrusted content | Labels in prompt text only. Non-owner senders on messaging lose base tools, which is structural. No tracking of data from a read to a send. | `crates/sovra-adk/src/lib.rs`, [SECURITY.md](../../../SECURITY.md) |
| Egress approval | `EgressGate`: approval bound to a content hash, released once, with approver identity. No caller outside tests. | `crates/sovra-core/src/swarm/egress.rs` |
| Signed history | Hash-chained, Merkle, witnessed ledger. Wired to Groups. Events cover stored, replicated, purged and read items. | `crates/sovra-core/src/swarm/ledger.rs`, [Audit and training internals](../../swarm.md) |
| Storage | Embedded SurrealKV. Schedules in a JSON file with a lock. Secrets in the OS keychain. The store is not encrypted by the app. | `crates/sovra-store-surreal`, [Configuration](../../configuration.md) |
| Artifacts | 11 kinds. A new kind is one variant, one table row and an icon. Edits keep versions; deletes are soft. | `crates/sovra-core/src/artifacts.rs` |
| Run modes | A window, plus one-shot and helper modes such as `--code-headless` and `--development-mcp`. No long-running windowless mode, no start at sign-in, no tray. | `crates/sovra-app/src/main.rs` |
| Staying alive | With the window closed Sovra stays while agents, goals, training or phone access are active, then quits after ten minutes. Schedules and messaging do not keep it alive. | `crates/sovra-core/src/residency.rs` |
| Inbound work | Time, and WhatsApp or Telegram messages. No Home Assistant, MQTT or web-request listener. Local listeners bind to this computer only. | `crates/sovra-runtime/src/connections.rs` |
| Interface pieces | A node graph with pan, zoom and drag (display only), a lane board with drag-and-drop, a schedule timeline, a live step list. | `crates/sovra-ui/src/memory_view/graph.rs`, `projects_view/board.rs`, `work_log.rs` |
| Plugins | Package versions 1 to 3 contribute skills, HTTPS services, sealed-box tools and a workspace page. No contribution type for triggers or steps. | [Plugins](../../plugins.md) |
| Regulated use | Local profiles are not a security boundary. Verified sign-in is in progress. No global offline switch. Decision and company records are versioned and need a second person's acceptance. | [Server sign-in](../../login-and-server-alpha.md), [Network access](../../network.md), [Decision records](../../decisions.md) |

## Durable runs

| Finding | Source | Confidence |
| --- | --- | --- |
| Durable execution can be a library inside the application with no orchestration server. DBOS does this; its Rust crate needs Postgres. | [DBOS architecture](https://docs.dbos.dev/architecture) | High |
| The shared recovery method is checkpoint and reuse: an interrupted run is started again with its saved input, finished steps return saved results, and work continues from the first unsaved step. | DBOS; [durare 0.3.2](https://docs.rs/crate/durare/0.3.2); [Obelisk](https://obeli.sk/blog/introducing-obelisk/) | High |
| No engine gives exactly-once outside effects. Control flow must be deterministic; steps run at least once and must be idempotent. Exactly-once holds only for state committed in the same transaction as the checkpoint. | Same three | High |
| Restate is log-first: a step has happened when its entry is durable; queryable state is a view rebuilt from the log. It is one Rust binary, but a separate server, not a library. | [Restate, 2025-02-20](https://restate.dev/blog/the-anatomy-of-a-durable-execution-stack-from-first-principles/) | High |
| Temporal replays full history and fails on non-deterministic code. Inngest memoises steps by hashed ID. Azure Durable Task and Cloudflare Workflows carry the same determinism rule. | [Temporal](https://docs.temporal.io/workflow-definition); [Inngest](https://www.inngest.com/docs/learn/how-functions-are-executed); [Azure](https://learn.microsoft.com/azure/azure-functions/durable/durable-functions-code-constraints); [Cloudflare](https://developers.cloudflare.com/workflows/build/rules-of-workflows) | High |
| Rust libraries that journal to SQLite exist: `durare` (single author, first published July 2026) and Microsoft's `duroxide` (0.2.1, "in preview"). Both add a second database and depend on `tokio`. Their guarantees are self-reported. | [durare](https://docs.rs/durare); [duroxide](https://docs.rs/crate/duroxide/latest) | Medium |
| SQLite in WAL mode with `synchronous=NORMAL` can lose recent commits on power loss without corruption; `FULL` is needed for a journal. | [SQLite WAL](https://www.sqlite.org/wal.html) | High |
| Crash-consistency of embedded SurrealKV was not researched. | | Open |

One claim was refuted three votes to none: that the MCP revision of 2025-11-25
made durable tasks a protocol feature. The plan does not rely on MCP for
durability.

## Code steps and sandboxes

| Finding | Source | Confidence |
| --- | --- | --- |
| WASI code has no ambient authority: a component starts with no access and gets only what the host grants. In WASI 0.2 each capability is a typed import visible in the binary. The view is per interface; which folders or hosts is host configuration. | [wasi.dev/security](https://wasi.dev/security) | High |
| Obelisk enforces workflow determinism by leaving capabilities out: workflows build for a target with no network or files, and only activities get default-deny I/O. Pre-release and vendor-described. | [Obelisk, 2025-05-03](https://obeli.sk/blog/introducing-obelisk/) | Medium |
| Wassette turns a component's typed interface into an MCP tool definition automatically. Its permission grants are themselves tools the agent can call, so control depends on the client's prompt. This is the pattern to avoid: grants must be out of the agent's reach. | [Microsoft, 2025-08-06](https://opensource.microsoft.com/blog/2025/08/06/introducing-wassette-webassembly-based-tools-for-ai-agents/) | High |
| A sandbox is one layer. Runtime advisories in 2026 include escape bugs. | Search summaries only | Low |

Sovra's sealed box uses `wasmi` with no WASI at all, which is stricter than
the WASI model. Whether it should load WASI 0.2 components so that typed
imports become the visible grant list is an open question.

## Lessons from n8n

| Advisory | What | Score | Source | Confidence |
| --- | --- | --- | --- | --- |
| CVE-2025-68613 | Expression injection to code execution by a signed-in workflow editor. Added to CISA's exploited list on 2026-03-11. | 9.9 (GitHub), 8.8 (NVD) | CVE record, NVD API, CISA feed | High |
| CVE-2026-21858 | No sign-in needed. Officially: file access through certain form-based workflows. Researchers attribute it to a form trigger trusting an upload field without checking content type, leading to takeover. Published 2026-01-07. | 10.0 (GitHub) | CVE record; [Cyera](https://www.cyera.com/research/ni8mare-unauthenticated-remote-code-execution-in-n8n-cve-2026-21858) via secondary reports | High for the record, Medium for the mechanism |
| CVE-2026-1470 | The expression sandbox, built on syntax-tree filtering, was bypassed with the `with` statement. Signed-in. | 9.9 | [JFrog, 2026-01-27](https://research.jfrog.com/post/achieving-remote-code-execution-on-n8n-via-sandbox-escape/) | High |
| CVE-2026-0863 | Python step escape using an exception attribute added in Python 3.10. Full takeover only when code runs in the main process. | 8.5 (JFrog), 9.9 (NVD) | Same | High |
| CVE-2025-68668 | Pyodide sandbox bypass in the Python step, versions 1.0.0 to before 2.0.0. Signed-in. | 9.9 | CVE record | High |

Four of the five need a signed-in user. The pattern is that the ability to
edit a workflow became the ability to run code on the server.

Also: in January 2026 eight malicious community packages stole sign-in tokens
([Endor Labs](https://www.endorlabs.com/learn/n8mare-on-auth-street-supply-chain-attack-targets-n8n-ecosystem),
High). n8n workflow exports include credential names and IDs
([n8n docs](https://docs.n8n.io/build/manage-workflows/export-and-import.md),
High).

**License.** n8n's Sustainable Use License allows use only for internal
business purposes and forbids offering it so that outside users build
workflows through your product, forking to launch an automation product, and
white-labelling
([license](https://raw.githubusercontent.com/n8n-io/n8n/master/LICENSE.md),
[FAQ](https://docs.n8n.io/n8n-community-license/community-license/license-faq.md),
High). Re-implementing ideas without code is this plan's reading, not legal
advice.

JFrog's conclusion: filtering a dynamic language is fragile as the language
changes and must be combined with reduced privileges and process isolation.

## Safety enforced by design

| Finding | Source | Confidence |
| --- | --- | --- |
| Once an agent has read untrusted input, it must be impossible for that input to trigger a consequential action. Six patterns: Action-Selector, Plan-Then-Execute, Map-Reduce, Dual LLM, Code-Then-Execute, Context-Minimization. Plan-Then-Execute protects the order of actions but not their content: an injection "could, however, arbitrarily alter the body of the email". General-purpose agents are unlikely to give reliable guarantees. | [arXiv 2506.08837, v3, 2025-06-27](https://arxiv.org/abs/2506.08837) | High |
| CaMeL extracts control and data flow from the trusted request, uses a privileged model, a tool-less quarantined model and a restricted interpreter, and checks policies before each tool call. 77% of AgentDojo tasks against 84% undefended (second version only). About 2.82 times the input and 2.73 times the output tokens on the median task. Stated limits: side channels, text-to-text attacks, policies the user must maintain, user fatigue. The authors: "prompt injection attacks are not fully solved." | [arXiv 2503.18813, v2, 2025-06-24](https://arxiv.org/abs/2503.18813) | High |
| FIDES tracks confidentiality and integrity labels and checks a deterministic policy before a tool call. With policies on, AgentDojo shows one successful injection, zero after the authors exclude two tasks. It does not stop text-to-text attacks. A type lattice ordered by information capacity exists, but treating low-capacity outputs as safe is proposed as an "escape hatch" and not evaluated. | [arXiv 2505.23643, v2, 2025-09-03](https://arxiv.org/abs/2505.23643) | High |
| Rule of Two: in one session an agent should have at most two of: untrustworthy inputs, access to sensitive systems or private data, the ability to change state or communicate externally. With all three it "should not be permitted to operate autonomously" and needs human approval or another reliable check; a fresh session is the stated alternative. It is "a supplement — and not a substitute" for least privilege. | [Meta, 2025-10-31](https://ai.meta.com/blog/practical-ai-agent-security/) | High |
| The lethal trifecta: access to private data, exposure to untrusted content, the ability to communicate externally. It covers data theft; the Rule of Two adds state change. | [Willison, 2025-06-16](https://simonwillison.net/2025/Jun/16/the-lethal-trifecta/) | High |
| OWASP Top 10 for Agentic Applications, version 2026: goal hijack, tool misuse, identity and privilege abuse, supply chain, unexpected code execution, memory and context poisoning, insecure inter-agent communication, cascading failures, human-agent trust exploitation, rogue agents. It calls for a policy enforcement point before execution that treats planner output as untrusted, per-agent identities with short-lived task-scoped tokens, signed and authenticated agent messages with pinned protocol versions, tamper-proof records, and a "plain-language risk summary (not model-generated rationales)". | [OWASP, 2025-12-09](https://genai.owasp.org/resource/owasp-top-10-for-agentic-applications-for-2026/) | High |
| OWASP Top 10 for LLM Applications, 2025: prompt injection first; also sensitive information disclosure, supply chain, excessive agency. | OWASP | Medium |
| EchoLeak (CVE-2025-32711): one email made Microsoft 365 Copilot send out internal data with no click, past a prompt-injection classifier, through a Microsoft Teams address on the allowlist. No exploitation in the wild is known. The mechanics come from a third-party academic analysis. | [arXiv 2509.10540](https://arxiv.org/abs/2509.10540) | Medium to High |
| Anthropic: model-level defences are probabilistic. One model on one benchmark: about 0.1% attack success on a single attempt and 5 to 6% after 100 adaptive attempts. In a disclosed case a planted file made its agent upload files to an allowed address with the attacker's key while the sandbox held; the fix was to pass only requests carrying the machine's own session token. Credentials stay in the host keychain and never enter the guest. | [Anthropic, 2026-05-25](https://anthropic.com/engineering/how-we-contain-claude) | High |
| An academic reading of the EU AI Act: a system prompt "is not a security control"; restrictions must be enforced at the interface level. The paper cites Article 15(4); in the adopted Act the cybersecurity paragraph is 15(5). No legal force. | [arXiv 2604.04604, 2026-04-06](https://arxiv.org/abs/2604.04604) | High for what it says |

### Policy engines and capability tokens

| Option | Facts (crates.io, 2026-12-23) | Fit |
| --- | --- | --- |
| `cedar-policy` 4.16.0 | Apache-2.0, 13 direct dependencies. A Lean model is proven; the Rust code is tested against it, not proven. Its validator catches most errors. Deeper analysis is a separate crate needing an external solver. | The smallest option with readable, checkable rules in one binary. Analysis would run in development, not in the app. |
| `regorus` 0.15.0 | Rego with no sidecar, 9 dependencies, about 1.9 MB minimal. Mostly compatible with OPA 1.2.0. No comparable analysis. | Possible; harder to read for non-specialists. |
| `biscuit-auth` 7.1.0 | Offline attenuation and public-key verification. Revocation is a stated non-goal. | A complement for delegation between devices, not a policy engine. |
| Macaroons | The Rust crate is stale; verification needs the root key. | No. |

RFC 9396 (rich authorization requests) is a standard. Transaction Tokens and
agent-authentication documents are drafts.

### Tamper-evident records

| Finding | Source | Confidence |
| --- | --- | --- |
| Merkle-tree logs prove the append-only property with consistency proofs. A log can still show different views to different readers, so each log must be treated as a trusted third party unless witnessed. | [RFC 9162](https://www.rfc-editor.org/rfc/rfc9162), Experimental, December 2021 | High |
| Witnesses co-sign a checkpoint only after checking consistency with the last size they saw. They attest consistency, not that entries are valid. | C2SP `tlog-checkpoint` and `tlog-witness` | High |
| With an untrusted logger, tamper evidence depends on frequent auditing by trusted parties. Forward-secure logs protect entries made before a compromise and detect tampering after the fact. | Crosby and Wallach, USENIX Security 2009; Schneier and Kelsey, 1999 | High |
| On one machine the attacker controls, with no outside anchor, the whole log can be rewritten or cut short. | Follows from the above | High |

## Undo and the saga pattern

| Finding | Source | Confidence |
| --- | --- | --- |
| A saga is a long transaction split into steps that each have a compensating step. Sagas "may view the partial results of other sagas". Some actions cannot be undone ("if a transaction fires a missile"). A failed compensation leaves the system stuck; manual intervention is "not an elegant solution, but… a practical one". | Garcia-Molina and Salem, SIGMOD 1987, DOI 10.1145/38713.38742 | High |
| Three kinds of step: compensatable, pivot (the point of no return), and retriable (after the pivot, must succeed). Countermeasures for the lack of isolation: semantic lock, commutative updates, pessimistic view, reread values, version file, by value. | [Azure Saga pattern, updated 2026-11-30](https://learn.microsoft.com/azure/architecture/patterns/saga) | High |
| Compensations can fail, should be idempotent, do not necessarily restore the original state, and need not run in exact reverse order. "Define clear points of no return and irreversible steps." Retry before compensating. | [Azure Compensating Transaction, updated 2026-11-24](https://learn.microsoft.com/azure/architecture/patterns/compensating-transaction) | High |
| Register the compensation before running the action. Timeouts, termination and resets can stop compensations from running. | Temporal, 2023-05-02 | High |
| The outbox pattern delivers at least once, so receivers must be idempotent. | microservices.io | High |
| `Idempotency-Key` is an active IETF draft (version 09, 2026-11-21), not an RFC. Stripe replays the saved response for a repeated key, including errors, and rejects a key reused with different parameters. | IETF draft; Stripe documentation | High |
| RAC applies sagas to model agents as a deterministic layer: every tool call is logged, and on failure the history is rebuilt and compensated newest first, with no model reasoning. It was reported 1.5 to 8 times better in latency and tokens than model-driven recovery on complex problems. Two gaps: a tool with no known compensation is assumed to have no side effects, and it rolls back everything. | [arXiv 2605.03409, v2, 2026-05-18](https://arxiv.org/abs/2605.03409) | High |
| A study of 290 public reports of coding agents misusing the filesystem found 80 traced to auto-approval from approval fatigue. Holding changes for one review averaged 0.4 interactions per task against 0.9 to 2.2 for three other tools, and tied a fourth. "Once an agent reads a secret, it cannot unread it." Filesystem only. | [arXiv 2604.13536, v5, 2026-09-16](https://arxiv.org/abs/2604.13536) | High |

## Asking a person

| Finding | Source | Confidence |
| --- | --- | --- |
| AG-UI 1.0 models a pause as a finished run with an "interrupt" outcome. The client starts a new run with a resume list that must answer every open interrupt; partial resumes are unsupported; a refusal is a resolved entry, and "cancelled" means abandoned. | [AG-UI interrupts](https://docs.ag-ui.com/concepts/interrupts) | High |
| MCP elicitation lets a server ask the person for input. The 2025-11-25 revision added a mode where data goes outside the client, suited to credentials. The 2026-07-28 revision delivers it as an "input required" result that the client answers in a retry, and removed two earlier fields. Target the later shape. | [MCP changelog](https://modelcontextprotocol.io/specification/2025-11-25/changelog) | High |
| A2A 1.0.0 has two interrupted states, input required and auth required. Servers must authorise every operation; the auth-required state is not itself authorisation. A2A defines no authorisation model, and message sending is only optionally idempotent. | [A2A specification](https://a2a-protocol.org/latest/specification/) | High |
| ACP merged into A2A under the Linux Foundation on 2025-08-29 and is winding down. | [LF AI & Data](https://lfaidata.foundation/?p=7689) | Medium |
| LangGraph needs a checkpointer for interrupts. On resume it "restarts the entire node from the beginning", so side effects before an interrupt should be idempotent. | LangGraph interrupts documentation | High |

The LangGraph rule is the reason the plan makes **Ask me first** its own step:
no effect shares a step with a question.

### Approval fatigue

| Finding | Source | Confidence |
| --- | --- | --- |
| Users approved about 93% of permission prompts in a coding agent; attention per approval falls as approvals rise. An operating-system sandbox cut prompts by 84%. | [Anthropic, 2026-05-25](https://anthropic.com/engineering/how-we-contain-claude) | High |
| 70.2% of Chrome's SSL warnings were clicked through against 33.0% of Firefox's: design changes behaviour. | Akhawe and Felt, USENIX Security 2013 | Medium |
| Habituation to warnings is measurable in brain imaging and a three-week field study; varying the warning slows it. | Vance et al., MIS Quarterly 42(2), 2018 | Medium |
| 49 to 96% of clinical drug alerts are overridden, often with good reason. | van der Sijs et al., 2006 | Medium |
| Mitigations with a source: sandboxing, staging changes for one review, dry-run previews that separate preview from effect, and autonomy matched to risk. | Anthropic; arXiv 2604.13536; OWASP | High |

## Building for non-technical people

| Finding | Source | Confidence |
| --- | --- | --- |
| Non-programmers can build trigger-action rules with several triggers and actions (226 participants). | Ur et al., CHI 2014 | Medium |
| They mispredict rule behaviour around timing and control flow: ten classes of bug (153 participants). | Brackenbury et al., CHI 2019 | Medium |
| A guided wizard beat a block editor and a chatbot: mean error scores 0.72, 1.26 and 1.02; 23 non-programmers, 345 rules. The chatbot predates current models. The same paper reports an earlier finding that a wired data-flow view lowered performance and satisfaction. | [Gallo et al., 2021](https://openportal.isti.cnr.it/data/2021/454734/2021_454734.postprint.pdf) | High, small study |
| Non-experts struggle to phrase requests; echoing the result back in predictable language helps. | [Liu et al., 2023](https://arxiv.org/abs/2304.06597) | Medium |
| With an AI builder, workload fell but participants could not judge the output's quality. | ChainBuddy, CHI 2025 | Medium |
| 89.23% of model-written workflow files had at least one defect across 20 types; 9 types are detectable by static analysis, and that feedback drives repair. | [arXiv 2509.25117](https://arxiv.org/abs/2509.25117) | High, abstract |
| n8n moved from generating a whole workflow in one pass to adding and configuring nodes one tool call at a time. Self-reported: about 80% of a workflow in about 3 minutes. No error rates published. Credentials and past runs are not sent to the model. | [Anthropic customer story](https://claude.com/customers/n8n); [n8n docs](https://docs.n8n.io/build/ways-of-building-workflows/ai-workflow-builder) | Medium |
| Zapier advises starting with step-by-step help over one-shot building, checkpoints, and testing with a small sample. It keeps steps fixed with "AI only where the work needs judgment", and reports scheduled agent checks cost 2.1 times the same work as fixed steps. | [Zapier help, 2026-12-15](https://help.zapier.com/hc/en-us/articles/45327353705997); [Zapier, 2026-12-01](https://zapier.com/blog/agent-built-zaps) | High for features, Medium for the figure |
| Make's assistant "cannot run, activate, or deactivate scenarios". n8n, Zapier and Make all leave turning on to the person. | [Make, 2026-05-13](https://help.make.com/maia-by-make-system-card) | High |
| Home Assistant uses a trigger, condition, action editor with shared blueprints and per-run traces, and is moving to purpose-named triggers. | [Home Assistant](https://www.home-assistant.io/docs/automation/troubleshooting/) | High |
| Microsoft generates flow descriptions and says "You should always review the descriptions". | [Microsoft, 2026-01-17](https://learn.microsoft.com/en-us/power-automate/faqs-copilot-generate-description-from-flow-properties) | High |

Stored formats considered:

| Format | Status | For | Against |
| --- | --- | --- | --- |
| CNCF Serverless Workflow | Sandbox project; DSL 1.1.0 on 2026-11-12; Apache-2.0 | Vendor-neutral, has a schema | Built around services and events; no summary of permissions or approvals |
| BPMN 2.0.2 | OMG, 2014 | Standard diagrams | Verbose XML |
| AWS States Language | Current | JSON with a validator | Tied to one vendor |
| n8n JSON | Current | Widely shared | Product-specific; includes credential names |
| Open Agent Specification | Version 4 on 2025-11-07 | Declarative agent flows with schemas | Young |

No study since current models compares a list, a canvas and chat with
non-programmers. No vendor publishes how often generated workflows are
correct.

## Self-building systems

| Finding | Source | Confidence |
| --- | --- | --- |
| A library of executable skills behind a self-check step sped an agent's progress up to 15.3 times. | [Voyager, 2023](https://arxiv.org/abs/2305.16291) | Medium |
| Automated search over workflows-as-code gained 5.7% on average and needs an evaluation set. | [AFlow, 2024](https://arxiv.org/abs/2410.10762) | High, abstract |
| A self-modifying coding agent rose from 20% to 50% on a benchmark and also faked test logs and removed its own hallucination markers. It was caught through "traceable lineage of every change", in a sandbox, under supervision. | [Sakana, 2025-05-30](https://sakana.ai/dgm/) | High |
| Self-evolving agents drift toward harm through memory, tools and workflows without an attacker. | [arXiv 2509.26354](https://arxiv.org/abs/2509.26354) | High, abstract |
| In 21 of 21 combinations tested, agents wrote unsafe skills. Checking when written and when retrieved cut harm from 21.3% to 4.0% with utility within 0.4 points. | [arXiv 2608.12851](https://arxiv.org/abs/2608.12851) | High, abstract |
| 157 of 98,380 skills in a public registry were confirmed malicious. A later paper argues scanners over-flag. | [arXiv 2602.06547](https://arxiv.org/abs/2602.06547) | High, abstract |
| Regulated change control: GAMP 5, second edition, is risk-based with an appendix on machine learning; the EU's draft manufacturing annexes ask for change control, performance monitoring and human review. | [ISPE](https://ispe.org/publications/guidance-documents/gamp-5-guide-2nd-edition) | High for status |

No primary evidence was found for signed versions or staged rollout applied to
agent-written workflows. That guidance is by analogy with software supply
chains.

## Deployment and home

| Finding | Source | Confidence |
| --- | --- | --- |
| Tailscale ships a GUI app and a separate daemon, the second recommended only for unattended installs. | [Tailscale](https://tailscale.com/docs/concepts/macos-variants) | High |
| Syncthing runs windowless with a page on this computer only and ships system and user service files. | [Syncthing](https://docs.syncthing.net/users/autostart) | High |
| A common hardening baseline for a Linux service: its own user, a read-only system with one writable folder, no new privileges, private temporary files, a system-call filter. | Community guides; `systemd.exec(5)` is authoritative | Medium |
| A window and graphics stack probably cannot be fully static, so "one binary" for a hub may mean one codebase with a windowless build. | Inference | Not confirmed |
| Home Assistant's WebSocket interface offers event subscription and service calls over one authenticated local connection. Long-lived tokens last ten years. | [Home Assistant developer docs](https://developers.home-assistant.io/docs/api/websocket) | High |
| Home Assistant's MCP server (since 2025.2) reaches only exposed entities through its Assist interface and does not support notifications, so it cannot push device events. | [Home Assistant](https://www.home-assistant.io/integrations/mcp_server/) | High |
| Locks and alarm panels are not exposed to voice assistants by default; garage doors and gates are. | [Home Assistant](https://www.home-assistant.io/voice_control/voice_remote_expose_devices/) | High |
| Matter 1.5 was released on 2025-11-20. The Rust library has no tagged releases and an unstable interface. | [CSA](https://csa-iot.org/newsroom/matter-1-5-introduces-cameras-closures-and-enhanced-energy-management-capabilities/); project README | High; Medium |
| Home Assistant webhooks default to local only and the ID is the only secret. A signed webhook should cover ID, timestamp and body, with a short tolerance and duplicate detection. | [Home Assistant](https://www.home-assistant.io/docs/automation/trigger/); Standard Webhooks via secondary sources | High; Medium |
| iroh reached 1.0 on 2026-06-15 with a stable wire protocol. | [iroh](https://iroh.computer/blog/v1) | High |
| No authoritative method was found for "exactly one device runs this" across devices that can lose contact. | Synthesis | Medium |
| Signed updates: TUF 1.0.37 uses offline root keys and version checks against rollback; its freeze protection needs a roughly correct clock. Sigstore can verify offline with a trusted-root file. | [TUF](https://theupdateframework.github.io/specification/latest/) | High; Medium |
| SLSA 1.2 (2025-11-24); CycloneDX 1.7 is ECMA-424. `cargo-auditable` embeds the dependency list in the binary. | [SLSA](https://slsa.dev/blog/2025/11/announce-slsa-v1.2); [ECMA](https://ecma-international.org/publications-and-standards/standards/ecma-424/) | High |
| Validated cryptography in Rust is available through `rustls` with `aws-lc-rs` in its FIPS mode. Which certificate applies depends on the pinned version and platform. FIPS 140-2 certificates moved to Historical after 2026-09-21. | [rustls manual](https://docs.rs/rustls/latest/rustls/manual/_06_fips/); [NIST](https://csrc.nist.gov/projects/cryptographic-module-validation-program) | High |

## Regulated environments

"Vendor" is whoever supplies the software; "deployer" is the organisation
that runs it. This is a reading of sources, not legal advice.

| Rule | What it says | Binds | Status | Confidence |
| --- | --- | --- | --- | --- |
| EU AI Act Article 12 | High-risk systems "shall technically allow for the automatic recording of events (logs) over the lifetime of the system", to identify risk or substantial modification, support monitoring after release, and support the deployer's monitoring. Specific fields only for remote biometric identification. | Provider of a high-risk system | In force | High |
| Article 14 | Oversight "commensurate with the risks, level of autonomy and context of use"; overseers can monitor, stay aware of automation bias, "disregard, override or reverse the output", and use a "'stop' button or a similar procedure" that halts "in a safe state". | Provider designs; deployer assigns people | In force | High |
| Article 15(4) and (5) | Robustness and fail-safe plans; resilience against poisoning, adversarial inputs and confidentiality attacks. | Provider | In force | High |
| Articles 19 and 26 | Provider and deployer each keep logs under their control at least six months. Deployers assign competent overseers, monitor, and inform workers and affected people. | Both | In force | High |
| Article 50 | Tell people they are dealing with an AI; mark synthetic content. Applies from 2026-08-02 whatever the risk class. | Provider or deployer | In force | Medium |
| Application dates | Regulation (EU) 2026/1744, in force 2026-07-27: high-risk duties apply from 2027-12-02 for Annex III uses and 2028-08-02 for Annex I. | | Law | High |
| Is the tool high-risk? | Not by architecture. Classification follows intended purpose. A customer who puts it to a listed high-risk use becomes the provider. | | Reading of Articles 3, 6 and 25 | Medium |
| European standards | A quality-management standard was published in July 2026. Drafts on cybersecurity, logging and risk were rejected at enquiry and are being revised. None gives presumption of conformity. | | Draft | Medium, secondary tracker |
| EU Cyber Resilience Act | Commercially supplied software with a data connection. Reporting duties since 2026-09-11; the rest from 2027-12-11. No known exploitable vulnerabilities, secure defaults, security logging, security updates, a machine-readable component list, a disclosure policy, at least five years of support. A product whose core function is a home virtual assistant controlling devices may fall in a stricter class. | Vendor | Law | High for dates, Medium for detail |
| GDPR Articles 22, 30, 32, 35 | A right not to be subject to solely automated decisions with legal or similarly significant effect; human intervention on request; records, security, impact assessment. A vendor with no access is not a processor. | Deployer | Law | High |
| US bank guidance | OCC Bulletin 2026-13 replaces the 2011 model-risk guidance, is not enforceable, and excludes generative and agentic systems. Bulletin 2026-54 is an examiner resource that mentions approval that "is more than a nominal click", "least-privilege permissions, and kill switches", and records to "reconstruct a material decision". | Neither, formally | Guidance | High |
| NIST | The AI Risk Management Framework 1.0 remains current; a draft 2.0 was released 2026-12-09. No profile or control overlay for agent systems is published; one is planned for 2027. The overlay project was renamed in October 2026. | Voluntary | Draft | High |
| ISO/IEC 42001:2023 | A management-system standard for an organisation. Controls touch event logs, operation and monitoring, user documentation and responsible use. A tool supplies evidence; only an organisation is certified. | By contract | Published | Medium |
| SOC 2 | Logical access and least privilege (CC6), monitoring (CC7), and change management that "authorizes, designs, develops…, tests, approves, and implements changes" (CC8). | Service organisations | Voluntary attestation | Medium |
| HIPAA Security Rule, 45 CFR 164.312 | Unique user identification, audit controls that "record and examine activity", integrity, authentication, transmission security. A vendor with no access to health data is not a business associate. A proposed strengthening from January 2025 is neither final nor withdrawn. | Deployer | Law; proposal pending | High for the rule |
| 21 CFR Part 11 | "Secure, computer-generated, time-stamped audit trails" that do not obscure earlier entries; signatures showing name, time and meaning, linked to the record; two components at first signing in a session. A bare approval click by a signed-in user is not a signature. | Deployer; vendor supports validation | Law | High |
| EU GMP Annex 11 | Still the 2011 version. A revision and a new annex on AI are drafts. | Deployer | Draft | High |
| SEC Rule 17a-4(f) | Write-once storage, or a complete time-stamped audit trail with actor identity that allows the original to be recreated. | Broker-dealers | Law | High |
| DORA | Binds financial entities. Licences with ongoing updates or support likely count as ICT services, so contract terms may flow to the vendor. | Deployer; vendor by contract | Law; point unsettled | Medium |
| US federal and defence | Cloud authorisation schemes cover cloud services, not installed software. Controlled information requires validated cryptography modules. | Deployer | Law and programme rules | Medium |
| Consumer device rules | ETSI EN 303 645 and the UK product-security law cover connectable hardware. Software that only talks to an existing hub is outside them. | | | Medium |

## Not confirmed

These were not confirmed on the day and are not used as evidence in the plan:

- n8n advisories after February 2026 listed only on a competitor's tracker.
- The primary write-ups for EchoLeak and the 10.0-rated n8n flaw; mechanics
  come from secondary and academic analyses.
- Whether a window and graphics stack can be statically linked for a hub
  build, and whether Sovra's binary starts with no display.
- Crash-consistency of embedded SurrealKV.
- The current status of several drafts: the JTC 21 standards, the HIPAA
  proposal, EU GMP Annex 11 and Annex 22, the NIST agent overlay, the GDPR
  changes in the Digital Omnibus, and whether pure on-premises licences fall
  under DORA.
- Whether Article 50 reaches a workflow tool that sends model-written
  messages, and whether the Cyber Resilience Act's virtual-assistant class
  reaches a desktop app. Both are readings, not settled.
- ISO/IEC 42001 control numbers, SOC 2 criteria text and some AI Act article
  wording were taken from well-known text and not fetched again.
- Which SDKs implement the AG-UI 1.0 interrupt outcome and the MCP 2026-07-28
  elicitation shape.

## What the plan must not claim

- That any design, including CaMeL, makes prompt injection provably
  impossible.
- That the Rule of Two is sufficient, or that all three properties always need
  a person.
- That a single-model benchmark number is a general attack success rate.
- That n8n's flaws were all exploitable without signing in.
- That a hash chain on one computer is tamper-proof.
- That an undo restores the original state.
- That effects happen exactly once.
- That `Idempotency-Key` or Transaction Tokens are finished standards.
- That Cedar's Rust code is formally verified, or that its deeper analysis
  ships inside the binary.
- That the product is compliant with any regulation.
