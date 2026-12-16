//! The sealed box plugin code runs in: the core `PluginCodeEngine` port on the
//! `wasmi` WebAssembly interpreter.
//!
//! A plugin module sees only what this crate links in: `sovra.log`, `sovra.mining`
//! and `sovra.take_reply` always, and `sovra.fetch` when its plugin lists internet
//! addresses (the runtime's `CodeHost` then checks every request against that list).
//! `mining` asks for measures and status for this plugin's own allowed activity.
//! The host decides which plugin is asking. There is no WASI, so no files, clock,
//! environment, randomness or programs. Every tool call gets a fresh instance with
//! an instruction budget and a memory cap, so a stuck or greedy module stops
//! instead of holding the computer, and nothing it does in one call survives into
//! the next.
//!
//! The module's side of the contract (documented in `docs/plugins.md`):
//!
//! - export `memory`, `sovra_alloc(len: i32) -> i32` and
//!   `sovra_call(name_ptr, name_len, args_ptr, args_len: i32) -> i64`;
//! - `sovra_call` receives the tool name and its JSON arguments in memory it
//!   allocated, and returns `(ptr << 32) | len` of a UTF-8 JSON reply,
//!   `{"text": "…"}` or `{"error": "…"}`;
//! - `mining(ptr, len: i32) -> i32` takes a JSON question (`text`, and optionally
//!   `experience`) and returns the length of a JSON reply: `{"text"}` whose text
//!   is the measures and status, or `{"error"}` when the question is refused.
//!   `take_reply(ptr: i32)` copies that reply into memory the module allocated.
//!   It also copies a fetch reply. Mining does not grant the network.
//! - `fetch(ptr, len: i32) -> i32` takes a JSON request (`url`, `method`,
//!   `headers`, `body`) and returns the length of the JSON reply
//!   (`{"status", "body"}` or `{"error"}`). It is linked only when the plugin
//!   lists addresses.

use std::sync::Arc;

use serde_json::{Value, json};
use sovra_core::mining::HostQuery;
use sovra_core::plugins::{
    CodeFetch, CodeHost, LoadedCode, MAX_FETCH_BODY_BYTES, MAX_FETCHES_PER_CALL, MAX_MODULE_BYTES,
    PluginCodeEngine,
};
use sovra_core::skills::SkillError;
use wasmi::{
    Caller, Config, Engine, Extern, ExternType, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TrapCode, TypedFunc, TypedResumableCall,
};

/// Instructions one tool call may run: a few seconds of work in the interpreter.
const FUEL_PER_CALL: u64 = 2_000_000_000;
/// Instructions run between looks at the clock.
const FUEL_SLICE: u64 = 50_000_000;
/// Longest one call may run on the clock. The instruction budget alone takes
/// longer on a slow or busy computer, and nothing else can stop the interpreter:
/// the caller gives up after a minute but the thread would keep going.
const MAX_CALL_TIME: std::time::Duration = std::time::Duration::from_secs(45);
const TOOK_TOO_LONG: &str = "The plugin's code took too long and was stopped.";
/// Linear memory one call may grow to.
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;
/// Largest tool name plus arguments handed in, and largest reply taken back.
const MAX_INPUT_BYTES: usize = 256 * 1024;
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
/// Function-table slots one call may hold. Without a cap a small module could
/// declare a table of a billion entries and make Sovra allocate gigabytes.
const MAX_TABLE_ELEMENTS: usize = 10_000;
/// Largest internet request a module may hand over: the body Sovra allows, room
/// for JSON escaping of it, and the address and headers.
const MAX_FETCH_REQUEST_BYTES: usize = MAX_FETCH_BODY_BYTES * 2 + 64 * 1024;
/// Largest pattern question read from guest memory. The host still refuses a
/// wider consent or another plugin; this only bounds the copy.
const MAX_MINING_REQUEST_BYTES: usize = 8 * 1024;
const MAX_LOG_LINES: usize = 32;
const MAX_LOG_BYTES: usize = 300;
const IMPORT_MODULE: &str = "sovra";

/// The sandbox. Cheap to share; each loaded module keeps its own engine handle.
#[derive(Debug, Clone)]
pub struct WasmCodeEngine {
    engine: Engine,
    fuel: u64,
    max_time: std::time::Duration,
}

impl Default for WasmCodeEngine {
    fn default() -> Self {
        let mut config = Config::default();
        config.consume_fuel(true);
        Self {
            engine: Engine::new(&config),
            fuel: FUEL_PER_CALL,
            max_time: MAX_CALL_TIME,
        }
    }
}

impl PluginCodeEngine for WasmCodeEngine {
    fn load(&self, module: &[u8], network: bool) -> Result<Arc<dyn LoadedCode>, SkillError> {
        if module.len() > MAX_MODULE_BYTES {
            return Err(refused("it is larger than 2 MB"));
        }
        let module = Module::new(&self.engine, module).map_err(|problem| {
            refused(&format!("it is not a valid WebAssembly module ({problem})"))
        })?;
        for import in module.imports() {
            let allowed = import.module() == IMPORT_MODULE
                && match import.name() {
                    "log" | "mining" | "take_reply" => true,
                    "fetch" => network,
                    _ => false,
                };
            if !allowed || !matches!(import.ty(), ExternType::Func(_)) {
                let wanted = format!("{}.{}", import.module(), import.name());
                return Err(refused(&if import.name() == "fetch" && !network {
                    "it asks for the internet but its sovra-plugin.json lists no addresses".into()
                } else {
                    format!("it asks for \"{wanted}\", which Sovra does not give plugin code")
                }));
            }
        }
        for (name, wanted) in [
            ("memory", "memory"),
            ("sovra_alloc", "func"),
            ("sovra_call", "func"),
        ] {
            let present = matches!(
                (module.get_export(name), wanted),
                (Some(ExternType::Memory(_)), "memory") | (Some(ExternType::Func(_)), "func")
            );
            if !present {
                return Err(refused(&format!("it does not export \"{name}\"")));
            }
        }
        let mut linker = Linker::<Guest>::new(&self.engine);
        link(&mut linker, network).map_err(|problem| {
            refused(&format!("the sandbox could not be prepared ({problem})"))
        })?;
        Ok(Arc::new(WasmCode {
            engine: self.engine.clone(),
            fuel: self.fuel,
            max_time: self.max_time,
            module,
            linker: Arc::new(linker),
        }))
    }
}

fn refused(reason: &str) -> SkillError {
    SkillError(format!("The plugin's code cannot run: {reason}."))
}

/// What one call's store holds: its limits, the host gate and the pending reply.
struct Guest {
    limits: StoreLimits,
    host: Arc<dyn CodeHost>,
    fetches: usize,
    reply: Option<Vec<u8>>,
    logs: usize,
}

#[derive(Debug)]
struct WasmCode {
    engine: Engine,
    fuel: u64,
    max_time: std::time::Duration,
    module: Module,
    linker: Arc<Linker<Guest>>,
}

impl std::fmt::Debug for Guest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Guest")
    }
}

impl LoadedCode for WasmCode {
    fn call(
        &self,
        tool: &str,
        arguments: &Value,
        host: Arc<dyn CodeHost>,
    ) -> Result<String, String> {
        self.call_timed(tool, arguments, host, clock_now)
    }
}

// Empty in production, so the call uses the real clock. Tests set it to move
// the budget past module startup without waiting out the wall clock.
std::thread_local! {
    static TEST_CLOCK: std::cell::RefCell<Option<Box<dyn FnMut() -> std::time::Instant>>> =
        const { std::cell::RefCell::new(None) };
}

fn clock_now() -> std::time::Instant {
    let custom = TEST_CLOCK.with(|slot| slot.borrow_mut().as_mut().map(|clock| clock()));
    custom.unwrap_or_else(std::time::Instant::now)
}

impl WasmCode {
    fn call_timed(
        &self,
        tool: &str,
        arguments: &Value,
        host: Arc<dyn CodeHost>,
        mut now: impl FnMut() -> std::time::Instant,
    ) -> Result<String, String> {
        let started = now();
        let arguments = serde_json::to_vec(arguments).map_err(|_| BROKEN.to_owned())?;
        if tool.len() + arguments.len() > MAX_INPUT_BYTES {
            return Err("The request for this tool is too large.".into());
        }
        let mut store = Store::new(
            &self.engine,
            Guest {
                // Growing past the cap answers -1 to the plugin, as WebAssembly
                // defines, so its own code can say what it could not do; it is
                // deliberately not made a trap (`memory_cannot_grow_past_the_cap`).
                limits: StoreLimitsBuilder::new()
                    .memory_size(MEMORY_LIMIT)
                    .memories(1)
                    .tables(4)
                    .table_elements(MAX_TABLE_ELEMENTS)
                    .instances(1)
                    .build(),
                host,
                fetches: 0,
                reply: None,
                logs: 0,
            },
        );
        store.limiter(|guest| &mut guest.limits);
        store.set_fuel(self.fuel).map_err(|_| BROKEN.to_owned())?;
        let instance = self
            .linker
            .instantiate_and_start(&mut store, &self.module)
            .map_err(|problem| {
                tracing::debug!(%problem, "plugin code did not start");
                match problem.as_trap_code() {
                    Some(TrapCode::OutOfFuel) => explain(&problem),
                    _ => "The plugin's code could not start: it asks for more than Sovra allows."
                        .to_owned(),
                }
            })?;
        // Starting the module and allocating its arguments are part of the
        // same budget as the fuel-slice loop. A call that has already used
        // the time never reaches that loop.
        if now().saturating_duration_since(started) >= self.max_time {
            return Err(TOOK_TOO_LONG.into());
        }
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| BROKEN.to_owned())?;
        let alloc: TypedFunc<i32, i32> = instance
            .get_typed_func(&store, "sovra_alloc")
            .map_err(|_| BROKEN.to_owned())?;
        let call: TypedFunc<(i32, i32, i32, i32), i64> = instance
            .get_typed_func(&store, "sovra_call")
            .map_err(|_| BROKEN.to_owned())?;
        let (name_ptr, name_len) = place(&mut store, alloc, memory, tool.as_bytes())?;
        let (args_ptr, args_len) = place(&mut store, alloc, memory, &arguments)?;
        if now().saturating_duration_since(started) >= self.max_time {
            return Err(TOOK_TOO_LONG.into());
        }
        let packed = self.run(
            &mut store,
            call,
            (name_ptr, name_len, args_ptr, args_len),
            started,
        )?;
        let packed = u64::from_ne_bytes(packed.to_ne_bytes());
        let (pointer, length) = (packed >> 32, packed & 0xffff_ffff);
        let length = usize::try_from(length).map_err(|_| BROKEN.to_owned())?;
        if length > MAX_OUTPUT_BYTES {
            return Err("The plugin's answer was too long.".into());
        }
        let mut reply = vec![0; length];
        memory
            .read(
                &store,
                usize::try_from(pointer).map_err(|_| BROKEN.to_owned())?,
                &mut reply,
            )
            .map_err(|_| BROKEN.to_owned())?;
        answer(&reply)
    }
}

impl WasmCode {
    /// Runs the tool with its instruction budget handed out in slices, looking at
    /// the clock between them, so a call ends by `max_time` on any computer.
    /// `started` is when the call began, before the module was instantiated.
    fn run(
        &self,
        store: &mut Store<Guest>,
        call: TypedFunc<(i32, i32, i32, i32), i64>,
        params: (i32, i32, i32, i32),
        started: std::time::Instant,
    ) -> Result<i64, String> {
        let mut unspent = store.get_fuel().map_err(|_| BROKEN.to_owned())?;
        let first = unspent.min(FUEL_SLICE);
        unspent -= first;
        store.set_fuel(first).map_err(|_| BROKEN.to_owned())?;
        let mut state = call
            .call_resumable(&mut *store, params)
            .map_err(|problem| explain(&problem))?;
        loop {
            match state {
                TypedResumableCall::Finished(packed) => return Ok(packed),
                TypedResumableCall::HostTrap(stopped) => return Err(explain(stopped.host_error())),
                TypedResumableCall::OutOfFuel(paused) => {
                    let held = store.get_fuel().map_err(|_| BROKEN.to_owned())?;
                    let needed = paused.required_fuel().saturating_sub(held);
                    let grant = unspent.min(FUEL_SLICE.max(needed));
                    if grant < needed || grant == 0 || started.elapsed() >= self.max_time {
                        tracing::debug!(
                            elapsed_ms = started.elapsed().as_millis(),
                            "plugin code stopped: out of time or instructions"
                        );
                        return Err(TOOK_TOO_LONG.into());
                    }
                    unspent -= grant;
                    store
                        .set_fuel(held.saturating_add(grant))
                        .map_err(|_| BROKEN.to_owned())?;
                    state = paused
                        .resume(&mut *store)
                        .map_err(|problem| explain(&problem))?;
                }
            }
        }
    }
}

const BROKEN: &str = "The plugin's code did not follow Sovra's plugin rules.";

/// The module's reply as text for the helper, or its own error sentence.
fn answer(reply: &[u8]) -> Result<String, String> {
    let value: Value = serde_json::from_slice(reply).map_err(|_| BROKEN.to_owned())?;
    match (
        value.get("text").and_then(Value::as_str),
        value.get("error").and_then(Value::as_str),
    ) {
        (Some(text), None) => Ok(text.to_owned()),
        (None, Some(error)) => Err(error.chars().take(1000).collect()),
        _ => Err(BROKEN.to_owned()),
    }
}

/// Plain words for a stopped call. Details stay in the log.
fn explain(problem: &wasmi::Error) -> String {
    tracing::debug!(%problem, "plugin code stopped");
    match problem.as_trap_code() {
        Some(TrapCode::OutOfFuel) => TOOK_TOO_LONG.into(),
        Some(_) => "The plugin's code crashed. Try again, or tell its maker.".into(),
        // Only Sovra's own functions stop a running call without a trap code, and
        // their messages are written for people (a blocked address, too many
        // requests).
        None => problem.to_string(),
    }
}

/// Copies `bytes` into memory the module allocated for them.
fn place(
    store: &mut Store<Guest>,
    alloc: TypedFunc<i32, i32>,
    memory: Memory,
    bytes: &[u8],
) -> Result<(i32, i32), String> {
    let length = i32::try_from(bytes.len()).map_err(|_| BROKEN.to_owned())?;
    let pointer = alloc
        .call(&mut *store, length)
        .map_err(|problem| explain(&problem))?;
    memory
        .write(
            &mut *store,
            usize::try_from(pointer).map_err(|_| BROKEN.to_owned())?,
            bytes,
        )
        .map_err(|_| BROKEN.to_owned())?;
    Ok((pointer, length))
}

fn read_guest(
    caller: &Caller<'_, Guest>,
    pointer: i32,
    length: i32,
    limit: usize,
) -> Result<Vec<u8>, wasmi::Error> {
    let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
        return Err(wasmi::Error::new(BROKEN));
    };
    let (Ok(pointer), Ok(length)) = (usize::try_from(pointer), usize::try_from(length)) else {
        return Err(wasmi::Error::new(BROKEN));
    };
    if length > limit {
        return Err(wasmi::Error::new("The plugin's request is too large."));
    }
    let mut bytes = vec![0; length];
    memory
        .read(caller, pointer, &mut bytes)
        .map_err(|_| wasmi::Error::new(BROKEN))?;
    Ok(bytes)
}

/// JSON the module returns from `sovra_call`: the measures as text, or a refusal.
fn pattern_envelope(host: &dyn CodeHost, request: &[u8]) -> Vec<u8> {
    let Ok(query) = serde_json::from_slice::<HostQuery>(request) else {
        return tool_error("The pattern question was not in the form Sovra expects.");
    };
    match host.mining(&query) {
        Ok(answer) => match serde_json::to_string(&answer) {
            Ok(encoded) => {
                serde_json::to_vec(&json!({"text": encoded})).unwrap_or_else(|_| tool_error(BROKEN))
            }
            Err(_) => tool_error(BROKEN),
        },
        Err(error) => tool_error(&error),
    }
}

fn tool_error(message: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"error": message})).unwrap_or_else(|_| {
        br#"{"error":"The plugin's code did not follow Sovra's plugin rules."}"#.to_vec()
    })
}

fn remember_reply(caller: &mut Caller<'_, Guest>, reply: Vec<u8>) -> Result<i32, wasmi::Error> {
    let reply = if reply.len() > MAX_OUTPUT_BYTES {
        tool_error("The pattern answer was too long.")
    } else {
        reply
    };
    let length = i32::try_from(reply.len()).map_err(|_| wasmi::Error::new(BROKEN))?;
    caller.data_mut().reply = Some(reply);
    Ok(length)
}

fn link(linker: &mut Linker<Guest>, network: bool) -> Result<(), wasmi::Error> {
    linker.func_wrap(
        IMPORT_MODULE,
        "log",
        |mut caller: Caller<'_, Guest>, pointer: i32, length: i32| -> Result<(), wasmi::Error> {
            if caller.data().logs >= MAX_LOG_LINES {
                return Ok(());
            }
            caller.data_mut().logs += 1;
            let length = length.clamp(0, i32::try_from(MAX_LOG_BYTES).unwrap_or(i32::MAX));
            let line = read_guest(&caller, pointer, length, MAX_LOG_BYTES)?;
            tracing::debug!(line = %String::from_utf8_lossy(&line), "plugin code");
            Ok(())
        },
    )?;
    // Local question. The host supplies the plugin identity and refuses a wider look.
    linker.func_wrap(
        IMPORT_MODULE,
        "mining",
        |mut caller: Caller<'_, Guest>, pointer: i32, length: i32| -> Result<i32, wasmi::Error> {
            let request = read_guest(&caller, pointer, length, MAX_MINING_REQUEST_BYTES)?;
            let reply = pattern_envelope(caller.data().host.as_ref(), &request);
            remember_reply(&mut caller, reply)
        },
    )?;
    linker.func_wrap(
        IMPORT_MODULE,
        "take_reply",
        |mut caller: Caller<'_, Guest>, pointer: i32| -> Result<(), wasmi::Error> {
            let reply = caller
                .data_mut()
                .reply
                .take()
                .ok_or_else(|| wasmi::Error::new(BROKEN))?;
            let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
                return Err(wasmi::Error::new(BROKEN));
            };
            let pointer = usize::try_from(pointer).map_err(|_| wasmi::Error::new(BROKEN))?;
            memory
                .write(&mut caller, pointer, &reply)
                .map_err(|_| wasmi::Error::new(BROKEN))
        },
    )?;
    if !network {
        return Ok(());
    }
    linker.func_wrap(
        IMPORT_MODULE,
        "fetch",
        |mut caller: Caller<'_, Guest>, pointer: i32, length: i32| -> Result<i32, wasmi::Error> {
            if caller.data().fetches >= MAX_FETCHES_PER_CALL {
                return Err(wasmi::Error::new(
                    "The plugin made too many internet requests for one answer.",
                ));
            }
            caller.data_mut().fetches += 1;
            let request = read_guest(&caller, pointer, length, MAX_FETCH_REQUEST_BYTES)?;
            let reply = match serde_json::from_slice::<CodeFetch>(&request) {
                Ok(request) => match caller.data().host.fetch(request) {
                    Ok(reply) => json!({"status": reply.status, "body": reply.body}),
                    Err(error) => json!({"error": error}),
                },
                Err(_) => json!({"error": "The request was not in the form Sovra expects."}),
            };
            let reply = serde_json::to_vec(&reply).map_err(|_| wasmi::Error::new(BROKEN))?;
            let length = i32::try_from(reply.len()).map_err(|_| wasmi::Error::new(BROKEN))?;
            caller.data_mut().reply = Some(reply);
            Ok(length)
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
