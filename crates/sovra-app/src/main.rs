//! SovraHarness desktop binary — the composition root.
//!
//! Process setup and wiring only: installer hooks, paths, logging, runtime, UI.
//! Logic belongs in the library crates.

mod client_env;
mod logging;
mod updater;

#[cfg(test)]
mod google_client;

use std::io::{IsTerminal as _, Write as _};
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context as _;
use sovra_core::{AgentConfig, MemoryStore};
use sovra_store_surreal::{StoreConfig, SurrealStore};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> anyhow::Result<ExitCode> {
    // Must run first: handles Velopack install/update/uninstall hooks and may exit.
    velopack::VelopackApp::build().run();

    // An approval hook must emit nothing on failure so the provider can
    // continue with its own prompt, even if the desktop is no longer open.
    #[cfg(target_os = "linux")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--terminal-agent-hook"))
    {
        let mut args = std::env::args_os().skip(2);
        if let (Some(provider), Some(endpoint), None) = (args.next(), args.next(), args.next())
            && let Some(provider) = provider.to_str()
        {
            sovra_runtime::run_terminal_hook(provider, &std::path::PathBuf::from(endpoint));
        }
        return Ok(ExitCode::SUCCESS);
    }

    // Chrome starts this for the helper in its window. Nothing but messages may
    // reach its output, so it runs before logging and everything else.
    #[cfg(unix)]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == sovra_runtime::CHROME_RELAY_FLAG)
    {
        let caller = std::env::args().nth(2).unwrap_or_default();
        return sovra_runtime::run_chrome_relay(&caller)
            .context("the Chrome connection ended")
            .map(|()| ExitCode::SUCCESS);
    }

    // `sovra --code-headless …`: one Code request without a window, for scripts and
    // CI. Arguments are checked before anything starts, so a typo costs nothing.
    let headless = if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == sovra_core::code::HEADLESS_FLAG)
    {
        match sovra_core::code::HeadlessRequest::parse(std::env::args().skip(2)) {
            Ok(request) => Some(request),
            Err(message) => {
                let mut stderr = std::io::stderr().lock();
                writeln!(stderr, "{message}\n{}", sovra_core::code::HEADLESS_USAGE)?;
                return Ok(ExitCode::from(2));
            }
        }
    } else {
        None
    };

    let dirs = directories::ProjectDirs::from("com", "Sovra", "SovraHarness")
        .context("could not resolve the user's home directory")?;
    let bridge = std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--development-mcp");
    let second = if bridge {
        let mut options = std::env::args_os().skip(2);
        match (options.next(), options.next()) {
            (None, None) => false,
            (Some(flag), None) if cfg!(debug_assertions) && flag == "--second" => true,
            _ => anyhow::bail!("invalid development bridge arguments for this build"),
        }
    } else {
        cfg!(debug_assertions)
            && std::env::var_os("SOVRA_SECOND_DEVELOPMENT").is_some_and(|value| value == "1")
            && std::env::var_os("SOVRA_DEV").is_some_and(|value| value == "1")
    };
    let data_dir = if second {
        second_development()
            .context("could not resolve the second development profile")?
            .data_local_dir()
            .to_owned()
    } else {
        data_directory(&dirs)
    };
    if headless.is_some() && data_dir.join("vault.json").exists() {
        let mut stderr = std::io::stderr().lock();
        writeln!(
            stderr,
            "Local data encryption is enabled for this Sovra profile. Unlock Sovra in the desktop app instead of running --code-headless."
        )?;
        return Ok(ExitCode::from(1));
    }
    let development_directory = data_dir.as_path().join("development-control");
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--remote-control-client")
    {
        let secret = device_key(
            credential_store(&data_dir).as_ref(),
            "remote-control-reference-phone-key",
        )
        .context("could not load the reference phone identity safely")?;
        return sovra_runtime::run_remote_reference(
            data_dir.join("remote-control-reference"),
            &remote_transport(Arc::new(move || Some(secret))),
        )
        .context("remote reference client failed")
        .map(|()| ExitCode::SUCCESS);
    }
    if bridge {
        return sovra_runtime::run_development_mcp(development_directory)
            .context("development MCP server failed")
            .map(|()| ExitCode::SUCCESS);
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == sovra_core::storage::local::SERVER_FLAG)
    {
        let database = std::env::args()
            .nth(2)
            .as_deref()
            .and_then(sovra_core::storage::local::LocalDatabase::from_slug)
            .context("unknown local database")?;
        return sovra_runtime::run_local_database_mcp_server(
            database,
            &data_dir.join("local-databases"),
        )
        .map(|()| ExitCode::SUCCESS)
        .context("local database MCP server failed");
    }
    // Sovra's built-in sample MCP server: no window, no database, just stdio.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == sovra_runtime::SAMPLE_SERVER_FLAG)
    {
        return sovra_runtime::run_sample_mcp_server()
            .context("sample MCP server failed")
            .map(|()| ExitCode::SUCCESS);
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == sovra_core::raspberry_pi::SERVER_FLAG)
    {
        let setup = std::env::args()
            .nth(2)
            .context("missing Raspberry Pi setup")?;
        return sovra_runtime::run_raspberry_pi_mcp_server(
            &setup,
            sovra_runtime::PiPrograms {
                credentials: Some(credential_store(&data_dir)),
                mpremote: std::env::var_os("SOVRA_MPREMOTE_PROGRAM")
                    .map_or_else(|| "mpremote".into(), Into::into),
            },
        )
        .context("Raspberry Pi plugin failed")
        .map(|()| ExitCode::SUCCESS);
    }
    // Beside the folder every copy of Sovra that uses this data agrees on.
    let running = data_dir.join("running");
    // `sovra --status`, `--show`, `--stop-agents`: ask the running copy, start nothing.
    let words: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|word| word.into_string().unwrap_or_default())
        .collect();
    if let Some(request) = sovra_runtime::ControlRequest::parse(words.iter().map(String::as_str)) {
        let request = match request {
            Ok(request) => request,
            Err(usage) => {
                writeln!(std::io::stderr().lock(), "{usage}")?;
                return Ok(ExitCode::from(2));
            }
        };
        let stdin = std::io::stdin();
        let mut typed = stdin.is_terminal().then(|| stdin.lock());
        return sovra_runtime::run_control(
            request,
            &running,
            typed
                .as_mut()
                .map(|typed| typed as &mut dyn std::io::BufRead),
            &mut std::io::stdout().lock(),
        )
        .map(ExitCode::from)
        .context("could not answer in this terminal");
    }
    // One Sovra per data folder, taken before anything opens that data. Kept until the
    // process ends. A headless run takes only the Code store's own lock, as before.
    let ownership = if headless.is_some() {
        None
    } else {
        match sovra_runtime::claim(&running) {
            Ok(sovra_runtime::Claim::Owner(ownership)) => Some(ownership),
            Ok(sovra_runtime::Claim::Shown(copy)) => {
                let executable = std::env::current_exe().unwrap_or_default();
                writeln!(
                    std::io::stdout().lock(),
                    "{}",
                    copy.shown_instead_of(VERSION, &executable)
                )?;
                return Ok(ExitCode::SUCCESS);
            }
            Ok(sovra_runtime::Claim::NotAnswering) => {
                writeln!(
                    std::io::stderr().lock(),
                    "Sovra is already running but does not answer. Nothing was started, so \
                     your work is safe. Try again in a moment."
                )?;
                // Process tests have no person to dismiss the native recovery dialog.
                #[cfg(debug_assertions)]
                if std::env::var_os("SOVRA_TEST_NO_DIALOG").is_some_and(|value| value == "1") {
                    return Ok(ExitCode::from(3));
                }
                return Ok(if sovra_ui::run_silent(silent_actions(&running)) {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(3)
                });
            }
            // Without the folder's lock Sovra still works as a single window that ends
            // when it is closed; a home folder without locks must not shut anyone out.
            Err(error) => {
                writeln!(std::io::stderr().lock(), "{error}")?;
                None
            }
        }
    };
    // Several worktrees can share one OS profile. Only its owning GUI may write here.
    let _second_profile_lock = if second {
        std::fs::create_dir_all(&data_dir)?;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(data_dir.join("session.lock"))?;
        lock.try_lock()
            .context("the second development profile is already in use")?;
        Some(lock)
    } else {
        None
    };
    // Installed builds ignore the development flag and all launch details.
    let dev_launch =
        cfg!(debug_assertions) && std::env::var_os("SOVRA_DEV").is_some_and(|value| value == "1");
    let development = sovra_runtime::DevelopmentConfig {
        second_instance: second,
        startup_enabled: Some(dev_launch),
        directory: development_directory,
        executable: std::env::current_exe().context("could not resolve Sovra executable")?,
    };
    let bug_reports = if headless.is_none() {
        sovra_runtime::BugReportStorage::install(data_dir.join("bug-reports"), VERSION).ok()
    } else {
        None
    };
    let _log_guard = logging::init(&data_dir.as_path().join("logs"))?;
    tracing::info!(version = VERSION, "starting SovraHarness");
    let mut session_namespace = [0_u8; 16];
    getrandom::fill(&mut session_namespace)
        .context("could not create unique conversation identities")?;

    let mut agent_config = AgentConfig::with_api_key(read_gemini_api_key());
    agent_config.searxng_base_url = read_searxng_base_url();
    // The composition root picks the memory backend; the runtime opens it on its own
    // executor. Swapping to a remote server (or another backend) happens here only.
    let vault_cipher = sovra_core::SharedVaultCipher::plaintext();
    let vault_keychain: Option<Arc<dyn sovra_providers::CredentialStore>> =
        (!dev_launch).then(|| {
            Arc::new(sovra_providers::OsCredentialStore)
                as Arc<dyn sovra_providers::CredentialStore>
        });
    let vault_manager = sovra_providers::vault::VaultManager::new(data_dir.clone(), vault_keychain);
    let encrypted_memory_slot: Arc<std::sync::Mutex<Option<SurrealStore>>> =
        Arc::new(std::sync::Mutex::new(None));
    let memory_dir = data_dir.as_path().join("memory");
    // One opening of the database serves both memory and workflow runs: a
    // folder has one owner at a time. The runs' store is handed over from
    // inside the memory factory, once the database is open.
    let (give_runs_store, take_runs_store) = sovra_runtime::workflow_store_handoff();
    let plain_memory_dir = memory_dir.clone();
    let memory: sovra_runtime::MemoryFactory = Box::new(move || {
        Box::pin(async move {
            let store = SurrealStore::open(StoreConfig::on_disk(plain_memory_dir)).await?;
            give_runs_store.give(Arc::new(store.clone()));
            Ok(Arc::new(store) as Arc<dyn MemoryStore>)
        })
    });
    // What carries out a workflow's file actions, on this computer's own
    // disks. Its records make a repeated call count once, so their folder is
    // the same on every start. Everything Sovra keeps is under the data
    // folder, the database included, and no workflow may be pointed there, nor
    // at the folders of the home folder that hold passwords and sign-ins.
    let workflow_files: Arc<dyn sovra_core::workflow_files::WorkflowFiles> =
        Arc::new(sovra_files::LocalWorkflowFiles::new(
            data_dir.as_path().join("workflow-records"),
            data_of_every_profile(&dirs, &data_dir),
            directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf()),
            started_at(),
        ));
    let model_repository = sovra_providers::ModelRepository::new(
        data_dir.as_path().join("models"),
        credential_store(&data_dir),
        read_model_keys(),
    )
    .with_vault(vault_cipher.clone());
    let project_files = Arc::new(
        sovra_files::LocalProjectFiles::new(data_dir.as_path().join("code").join("snapshots"))
            .with_vault(vault_cipher.clone()),
    );
    let file_store = Arc::new(
        sovra_files::LocalFileStore::new(data_dir.as_path().join("attachments"))
            .with_vault(vault_cipher.clone()),
    );
    let plugin_store = Arc::new(
        sovra_skills::LocalPluginStore::new(data_dir.as_path().join("plugins"))
            .with_vault(vault_cipher.clone()),
    );
    let groups = open_group_wiring(&data_dir.as_path().join("groups"), &vault_cipher);
    let vault_config = {
        let open_dir = memory_dir.clone();
        let open_cipher = vault_cipher.clone();
        let open_slot = Arc::clone(&encrypted_memory_slot);
        let open_encrypted_memory: sovra_runtime::VaultMemoryOp = Arc::new(move || {
            let dir = open_dir.clone();
            let cipher = open_cipher.clone();
            let slot = Arc::clone(&open_slot);
            Box::pin(async move {
                let store = SurrealStore::open(StoreConfig::encrypted_on_disk(dir, cipher)).await?;
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(store.clone());
                }
                Ok(Arc::new(store) as Arc<dyn MemoryStore>)
            })
        });
        let enc_dir = memory_dir.clone();
        let enc_cipher = vault_cipher.clone();
        let enc_slot = Arc::clone(&encrypted_memory_slot);
        let migrate_memory_to_encrypted: sovra_runtime::VaultMemoryOp = Arc::new(move || {
            let dir = enc_dir.clone();
            let cipher = enc_cipher.clone();
            let slot = Arc::clone(&enc_slot);
            Box::pin(async move {
                let store = SurrealStore::migrate_plaintext_to_encrypted(&dir, &cipher).await?;
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(store.clone());
                }
                Ok(Arc::new(store) as Arc<dyn MemoryStore>)
            })
        });
        let dec_dir = memory_dir;
        let dec_cipher = vault_cipher.clone();
        let dec_slot = Arc::clone(&encrypted_memory_slot);
        let migrate_memory_to_plaintext: sovra_runtime::VaultMemoryOp = Arc::new(move || {
            let dir = dec_dir.clone();
            let cipher = dec_cipher.clone();
            let slot = Arc::clone(&dec_slot);
            Box::pin(async move {
                let store = SurrealStore::migrate_encrypted_to_plaintext(&dir, &cipher).await?;
                if let Ok(mut guard) = slot.lock() {
                    *guard = None;
                }
                Ok(Arc::new(store) as Arc<dyn MemoryStore>)
            })
        });
        let flush_slot = Arc::clone(&encrypted_memory_slot);
        let flush_encrypted_memory: sovra_runtime::VaultFlushOp = Arc::new(move |_store| {
            let slot = Arc::clone(&flush_slot);
            Box::pin(async move {
                // Take the handle so locking/shutdown drops the in-memory DB right after flushing.
                let active = slot.lock().ok().and_then(|mut guard| guard.take());
                if let Some(store) = active {
                    store.flush_encrypted().await?;
                }
                Ok(())
            })
        });
        let migrate_models = model_repository.clone();
        let migrate_files = Arc::clone(&file_store);
        let migrate_snapshots = Arc::clone(&project_files);
        let migrate_plugins = Arc::clone(&plugin_store);
        let migrate_groups = Arc::clone(&groups.migrate);
        let migrate_adapters: sovra_runtime::VaultMigrateAdaptersOp = Arc::new(move |encrypt| {
            migrate_models
                .migrate_connections_vault(encrypt)
                .map_err(|error| error.to_string())?;
            migrate_files
                .migrate_attachments_vault(encrypt)
                .map_err(|error| error.to_string())?;
            migrate_snapshots
                .migrate_snapshots_vault(encrypt)
                .map_err(|error| error.to_string())?;
            migrate_plugins
                .migrate_vault(encrypt)
                .map_err(|error| error.to_string())?;
            migrate_groups(encrypt)?;
            Ok(())
        });
        sovra_runtime::VaultConfig {
            data_dir: data_dir.clone(),
            manager: vault_manager,
            cipher: vault_cipher.clone(),
            open_encrypted_memory,
            migrate_memory_to_encrypted,
            migrate_memory_to_plaintext,
            flush_encrypted_memory,
            migrate_adapters,
        }
    };
    // One owner for the local model server, shared by chat and by Training's
    // "Add to Ollama", so Ollama is never started twice.
    let local_servers: Arc<dyn sovra_core::models::ModelReadiness> = Arc::new(
        sovra_runtime::LocalModelServers::new(ollama_programs()).with_context(ollama_context()),
    );
    let model_outlets = Arc::new(sovra_providers::HttpModelOutlets::new(
        credential_store(&data_dir),
        Some(local_servers.clone()),
    ));
    let models = sovra_runtime::ModelsConfig {
        readiness: Some(local_servers),
        repository: model_repository,
        providers: vec![
            Arc::new(sovra_providers::OpenRouterProvider),
            Arc::new(sovra_providers::OllamaProvider),
            Arc::new(sovra_providers::CompatibleProvider),
            Arc::new(sovra_providers::AnthropicProvider),
        ],
        // Laya's code is compiled into this executable; only its weights are fetched,
        // once, into the app data folder when the person asks for them.
        laya: Some(sovra_runtime::LayaSetup {
            dir: data_dir.as_path().join("laya"),
            loader: Arc::new(sovra_laya::CpuLayaLoader),
        }),
        hardware: Some(Arc::new(sovra_train::probe_system_hardware)),
    };
    // WhatsApp credentials (Signal keys) live in one SQLite file in the app data directory.
    let whatsapp = sovra_whatsapp::WhatsAppChannel::new(data_dir.as_path().join("whatsapp"));
    // The Telegram bot token is an API key: it goes where model keys go (keychain, or the
    // SOVRA_DEV plaintext files in debug builds).
    let telegram = sovra_telegram::TelegramChannel::new(Arc::new(KeychainTokenStore(
        credential_store(&data_dir),
    )))
    .map_err(|error| tracing::warn!(%error, "telegram linking unavailable"))
    .ok();
    let google = sovra_google::GoogleAdapter::new(
        read_google_sources(),
        Arc::new(CredentialVault(credential_store(&data_dir))),
    )
    .context("failed to prepare Google connections")?;
    let github = sovra_github::GitHubAdapter::new(
        read_github_client_id(),
        sovra_github::Endpoints::default(),
        Arc::new(CredentialVault(credential_store(&data_dir))),
    )
    .context("failed to prepare GitHub connections")?;
    let microsoft = sovra_microsoft::Microsoft::new(sovra_runtime::background_vault(Arc::new(
        CredentialVault(credential_store(&data_dir)),
    )))
    .context("failed to prepare Microsoft connections")?;
    let client = sovra_runtime::start_with_services(
        VERSION,
        agent_config,
        sovra_runtime::RuntimeServices {
            auth_plugin: std::env::current_exe().ok().and_then(|path| {
                path.parent().map(|directory| {
                    if cfg!(target_os = "macos") {
                        directory.join("sovra-auth.app/Contents/MacOS/sovra-auth")
                    } else {
                        directory.join("sovra-auth").join(if cfg!(windows) {
                            "sovra-auth.exe"
                        } else {
                            "sovra-auth"
                        })
                    }
                })
            }),
            voice: Some(sovra_runtime::VoiceConfig {
                directory: data_dir.as_path().join("voice"),
                audio: Arc::new(sovra_audio::NativeAudio),
            }),
            playback: Some(Arc::new(sovra_audio::NativeAudio)),
            code: Some(sovra_runtime::CodeConfig {
                directory: data_dir.as_path().join("code"),
                global_instructions: global_instruction_files(),
                variables: Arc::new(sovra_core::code::ConfigVariables::new(
                    std::env::vars_os()
                        .filter_map(|(name, value)| {
                            Some((name.into_string().ok()?, value.into_string().ok()?))
                        })
                        .collect(),
                )),
                global_config: directories::UserDirs::new()
                    .map(|dirs| dirs.home_dir().join(".config").join("opencode")),
                global_commands: directories::UserDirs::new().map(|dirs| {
                    dirs.home_dir()
                        .join(".config")
                        .join("opencode")
                        .join("commands")
                }),
                files: Some(project_files),
                projects: directories::UserDirs::new()
                    .map(|dirs| dirs.home_dir().join("Sovra Projects")),
                skill_files: Some(Arc::new(sovra_skills::LocalSkillFiles)),
                agent_files: Some(Arc::new(sovra_skills::LocalAgentFiles)),
                home: directories::UserDirs::new().map(|dirs| dirs.home_dir().to_path_buf()),
                skill_library: Some(data_dir.as_path().join("skills")),
            }),
            training: Some(sovra_runtime::TrainingConfig {
                engine: Arc::new(sovra_train::BurnTrainingEngine::default()),
                directory: data_dir.as_path().join("training"),
                outlets: Some(model_outlets),
                tuner: Some(Arc::new(sovra_tune::CandleTuneEngine::new())),
            }),
            memory: Some(memory),
            memory_extraction_slots: read_memory_extraction_slots(),
            search_helper: built_in_search_helper(),
            models: Some(models),
            files: Some(file_store),
            plugins: Some(plugin_store),
            plugin_hosts: sovra_core::plugins::GitHubHosts::default(),
            plugin_code: Some(Arc::new(sovra_wasm::WasmCodeEngine::default())),
            skills: Some(Arc::new(sovra_skills::LocalSkillStore::new(
                data_dir.as_path().join("skills"),
            ))),
            index: Some(Arc::new(sovra_files::LocalFileIndex::new(
                data_dir.as_path().join("file-index"),
            ))),
            messaging: sovra_runtime::MessagingChannels {
                whatsapp: Some(Arc::new(whatsapp)),
                telegram: telegram.map(|channel| {
                    Arc::new(channel) as Arc<dyn sovra_core::connections::MessagingChannel>
                }),
            },
            // Continue with Google reads the adapter: saved client, else
            // environment, else baked. A separate startup config would disagree.
            signin: None,
            google: Some(Arc::new(google)),
            github: Some(Arc::new(github)),
            bug_reports,
            microsoft: Some(Arc::new(microsoft)),
            storage: Some(sovra_runtime::StorageConfig {
                connector: Arc::new(sovra_providers::HttpStorage::new(credential_store(
                    &data_dir,
                ))),
                directory: data_dir.as_path().join("storage"),
            }),
            development: Some(development),
            presence: ownership
                .as_ref()
                .map(|ownership| ownership.config(VERSION, Some(exit_process()))),
            remote_control: Some(remote_services(&data_dir)),
            probes: Vec::new(),
            terminal: Some(terminal_config(data_dir.as_path())),
            mcp_sample_program: std::env::current_exe().ok(),
            mcp_catalogue: Some(
                data_dir
                    .as_path()
                    .join("connected-services")
                    .join("services.json"),
            ),
            groups: Some(group_services(
                &data_dir,
                Arc::clone(&groups.store),
                groups.more.clone(),
            )),
            schedules: Some(Arc::new(
                sovra_runtime::JsonScheduleStore::new(data_dir.as_path().join("schedules.json"))
                    .with_vault(vault_cipher),
            )),
            vault: Some(vault_config),
            schedule_search: None,
            notifications: Some(data_dir.as_path().join("notifications")),
            recording_selector: if cfg!(target_os = "macos") {
                std::env::var_os("SOVRA_SYSTEM_AUDIO_DEVICE").and_then(|v| v.into_string().ok())
            } else if cfg!(target_os = "linux")
                && std::env::var_os("WAYLAND_DISPLAY").is_none()
                && !std::env::var_os("XDG_SESSION_TYPE")
                    .is_some_and(|s| s.eq_ignore_ascii_case("wayland"))
            {
                std::env::var_os("DISPLAY").and_then(|v| v.into_string().ok())
            } else {
                None
            },
            projects: Some(data_dir.as_path().join("projects")),
            screen_packages: Some(data_dir.as_path().join("screen-packages")),
            map_tiles_dir: Some(data_dir.as_path().join("map-tiles")),
            updates: Some(sovra_runtime::UpdatesConfig {
                updater: Arc::new(updater::VelopackUpdater::new(read_update_feed())),
                directory: data_dir.as_path().join("updates"),
                policy: sovra_core::updates::CheckPolicy::default(),
                startup_delay: std::time::Duration::from_secs(20),
            }),
            workflows: Some(sovra_runtime::WorkflowServices::new(
                take_runs_store,
                sovra_runtime::WorkflowActions::BuiltIn {
                    files: workflow_files,
                },
            )),
        },
    )
    .context("failed to start the runtime")?;
    let outcome = if let Some(request) = headless {
        // JSON lines on stdout only; logs stay in the log file (and stderr in debug).
        let ok = sovra_runtime::run_code_headless(&client, &request, &mut std::io::stdout().lock())
            .context("could not write the headless output")?;
        if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        }
    } else {
        let launch = dev_launch.then(|| {
            let note = |key| {
                std::env::var_os(key)
                    .and_then(|s| s.into_string().ok())
                    .unwrap_or_default()
            };
            sovra_ui::DevelopmentLaunch::new(
                std::process::id(),
                &note("SOVRA_DEV_AGENT"),
                &note("SOVRA_DEV_SESSION"),
                &note("SOVRA_DEV_GOAL"),
                &note("SOVRA_DEV_TEST"),
            )
        });
        sovra_ui::run(
            client.clone(),
            u128::from_be_bytes(session_namespace),
            launch,
        );
        ExitCode::SUCCESS
    };
    client
        .shutdown_blocking()
        .context("runtime did not finish shutting down")?;

    tracing::info!("exiting");
    Ok(outcome)
}

/// The two buttons of the window about a copy that does not answer. Once the folder is
/// free a new process starts Sovra: this one's event loop is taken by that window, and
/// on macOS it never returns.
fn silent_actions(running: &std::path::Path) -> sovra_ui::SilentActions {
    use sovra_ui::SilentStep;
    fn open(ownership: sovra_runtime::Ownership) -> SilentStep {
        // The new process takes the folder itself.
        drop(ownership);
        let started = std::env::current_exe().and_then(|program| {
            std::process::Command::new(program)
                .args(std::env::args_os().skip(1))
                .spawn()
        });
        match started {
            Ok(_) => SilentStep::Done,
            Err(error) => SilentStep::Failed(format!("Sovra could not start: {error}")),
        }
    }
    let (again, stop) = (running.to_owned(), running.to_owned());
    sovra_ui::SilentActions {
        try_again: Arc::new(move || match sovra_runtime::claim(&again) {
            Ok(sovra_runtime::Claim::Owner(ownership)) => open(ownership),
            Ok(sovra_runtime::Claim::Shown(_)) => SilentStep::Done,
            Ok(sovra_runtime::Claim::NotAnswering) => SilentStep::StillSilent,
            Err(error) => SilentStep::Failed(error.to_string()),
        }),
        stop_and_open: Arc::new(move || match sovra_runtime::stop_and_claim(&stop) {
            Ok(ownership) => open(ownership),
            Err(error) => SilentStep::Failed(error.to_string()),
        }),
    }
}

/// Ends a process whose window stayed after a stop that was asked for from outside
/// (a signal, `sovra --stop-agents`). Everything is saved by then, or the time for
/// saving is over.
#[expect(
    clippy::exit,
    clippy::disallowed_methods,
    reason = "the last resort when the window's own event loop no longer returns to main"
)]
fn exit_process() -> sovra_runtime::ExitProcess {
    Arc::new(|saved| {
        tracing::warn!(saved, "the window did not close by itself; ending Sovra");
        std::process::exit(i32::from(!saved))
    })
}

/// Standing instructions a developer may already keep for other coding helpers,
/// read in this order; the first that exists is used.
fn global_instruction_files() -> Vec<std::path::PathBuf> {
    let Some(dirs) = directories::UserDirs::new() else {
        return Vec::new();
    };
    let home = dirs.home_dir();
    vec![
        home.join(".config").join("opencode").join("AGENTS.md"),
        home.join(".claude").join("CLAUDE.md"),
    ]
}

#[expect(
    clippy::disallowed_methods,
    reason = "the composition root reads background capacity once at startup"
)]
fn read_memory_extraction_slots() -> usize {
    std::env::var("SOVRA_MEMORY_EXTRACTION_SLOTS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(sovra_core::DEFAULT_MEMORY_EXTRACTION_SLOTS)
}

/// How many tokens an Ollama that Sovra starts makes room for. `None` leaves the
/// size to the person who has set one for Ollama themselves.
fn ollama_context() -> Option<u32> {
    std::env::var_os("OLLAMA_CONTEXT_LENGTH")
        .is_none_or(|value| value.is_empty())
        .then_some(32_768)
}

/// The search helper compiled into this copy of Sovra. A build made without its model
/// (see `cargo xtask fetch-embedder`) has none, and saved details are then found by
/// matching words or through a service the person chooses.
fn built_in_search_helper() -> Option<sovra_core::BuiltInSearchHelper> {
    let Some(embedder) = sovra_embed::BundledEmbedder::load() else {
        tracing::warn!("this build carries no built-in search helper");
        return None;
    };
    Some(sovra_core::BuiltInSearchHelper {
        model: sovra_embed::MODEL_ID.to_owned(),
        embedder: Arc::new(embedder),
    })
}

#[expect(
    clippy::disallowed_methods,
    reason = "the composition root reads environment credentials once at startup"
)]
fn read_model_keys() -> std::collections::BTreeMap<String, sovra_core::models::ModelSecret> {
    [
        ("openrouter", "OPENROUTER_API_KEY"),
        ("ollama", "OLLAMA_API_KEY"),
    ]
    .into_iter()
    .filter_map(|(id, variable)| {
        std::env::var(variable)
            .ok()
            .filter(|key| !key.trim().is_empty())
            .map(|key| {
                (
                    id.to_owned(),
                    sovra_core::models::ModelSecret(key.trim().to_owned()),
                )
            })
    })
    .collect()
}

/// The moment Sovra starts, for what is cleared away by age at start-up.
fn started_at() -> sovra_core::Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    sovra_core::Timestamp(millis)
}

/// Terminal settings live beside the other app data; commands start in the person's
/// home folder, in their own shell.
#[expect(
    clippy::disallowed_methods,
    reason = "sovra-app is the composition root and reads process environment variables once at startup"
)]
fn terminal_config(data_dir: &std::path::Path) -> sovra_runtime::TerminalConfig {
    let working_dir = directories::BaseDirs::new().map_or_else(
        || data_dir.to_path_buf(),
        |base| base.home_dir().to_path_buf(),
    );
    sovra_runtime::TerminalConfig {
        settings_path: data_dir.join("terminal").join("settings.json"),
        working_dir,
        login_shell: std::env::var("SHELL")
            .ok()
            .filter(|shell| !shell.trim().is_empty()),
        search_path: std::env::var_os("PATH"),
        use_login_env: true,
    }
}

/// `SOVRA_UPDATE_FEED`: a feed URL or local folder to update from instead of the
/// published releases, for trying a release on an installed copy before publishing.
#[expect(
    clippy::disallowed_methods,
    reason = "sovra-app is the composition root and reads process environment variables once at startup"
)]
fn read_update_feed() -> Option<String> {
    std::env::var("SOVRA_UPDATE_FEED")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[expect(
    clippy::disallowed_methods,
    reason = "sovra-app is the composition root and reads process environment variables once at startup"
)]
/// Optional: web search needs no setup. A self-hosted `SearXNG` only adds a source.
fn read_searxng_base_url() -> Option<String> {
    std::env::var("SOVRA_SEARXNG_URL")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[expect(
    clippy::disallowed_methods,
    reason = "sovra-app is the composition root and reads process environment variables once at startup"
)]
fn read_gemini_api_key() -> Option<String> {
    first_non_blank(
        std::env::var("GEMINI_API_KEY").ok(),
        std::env::var("GOOGLE_API_KEY").ok(),
    )
}

/// The first value that says something. A variable that is set but empty
/// (`export GEMINI_API_KEY=` in a shell profile) must not hide the next one.
fn first_non_blank(first: Option<String>, second: Option<String>) -> Option<String> {
    [first, second]
        .into_iter()
        .flatten()
        .find(|value| !value.trim().is_empty())
}

/// Keeps the Telegram bot token beside the model keys, under one fixed credential id.
struct KeychainTokenStore(Arc<dyn sovra_providers::CredentialStore>);

impl KeychainTokenStore {
    const ID: &'static str = "telegram-bot-token";
}

impl sovra_telegram::TokenStore for KeychainTokenStore {
    fn load(&self) -> Option<String> {
        self.0
            .get(Self::ID)
            .ok()
            .map(|secret| secret.0)
            .filter(|token| !token.trim().is_empty())
    }

    fn save(&self, token: &str) -> Result<(), String> {
        self.0
            .set(Self::ID, &sovra_core::models::ModelSecret(token.to_owned()))
            .map_err(|error| error.to_string())
    }

    fn clear(&self) -> Result<(), String> {
        self.0.delete(Self::ID).map_err(|error| error.to_string())
    }
}

/// The Google Cloud "Desktop app" OAuth client. A client id saved in Settings
/// wins. Otherwise the environment overrides a value baked in at compile time
/// (`SOVRA_GOOGLE_CLIENT_ID` / `_SECRET`). A desktop-app secret is not
/// confidential (RFC 8252 §8.5); PKCE protects the flow either way.
#[expect(
    clippy::disallowed_methods,
    reason = "sovra-app is the composition root and reads process environment variables once at startup"
)]
fn read_google_sources() -> sovra_google::ClientSources {
    let from_env = |id_name: &str, secret_name: &str| {
        client_config(std::env::var(id_name).ok(), std::env::var(secret_name).ok())
    };
    sovra_google::ClientSources {
        environment: from_env("SOVRA_GOOGLE_CLIENT_ID", "SOVRA_GOOGLE_CLIENT_SECRET"),
        baked: client_config(
            option_env!("SOVRA_GOOGLE_CLIENT_ID").map(str::to_owned),
            option_env!("SOVRA_GOOGLE_CLIENT_SECRET").map(str::to_owned),
        )
        .or_else(read_dev_google_client_file),
    }
}

/// Debug-only fallback for `cargo xtask dev`: reads the primary checkout's
/// `google-client.env` when no client values were baked in at compile time.
/// Release builds ignore this variable completely.
#[expect(
    clippy::disallowed_methods,
    reason = "sovra-app reads development fallback configuration once at startup"
)]
fn read_dev_google_client_file() -> Option<sovra_google::ClientConfig> {
    if !cfg!(debug_assertions) || std::env::var("SOVRA_DEV").as_deref() != Ok("1") {
        return None;
    }
    let file = std::env::var_os("SOVRA_DEV_GOOGLE_CLIENT_FILE")?;
    let contents = std::fs::read_to_string(file).ok()?;
    client_config(
        client_env::lookup(&contents, "SOVRA_GOOGLE_CLIENT_ID"),
        client_env::lookup(&contents, "SOVRA_GOOGLE_CLIENT_SECRET"),
    )
}

/// The public client id of Sovra's GitHub OAuth App (device flow on). The
/// environment overrides a value baked in at compile time (`SOVRA_GITHUB_CLIENT_ID`).
/// Without one, Connect GitHub walks the person through pasting a key instead.
#[expect(
    clippy::disallowed_methods,
    reason = "sovra-app is the composition root and reads process environment variables once at startup"
)]
fn read_github_client_id() -> Option<String> {
    std::env::var("SOVRA_GITHUB_CLIENT_ID")
        .ok()
        .or_else(|| option_env!("SOVRA_GITHUB_CLIENT_ID").map(str::to_owned))
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
}

fn client_config(id: Option<String>, secret: Option<String>) -> Option<sovra_google::ClientConfig> {
    let client_id = id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())?;
    let client_secret = secret
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    Some(sovra_google::ClientConfig {
        client_id,
        client_secret,
    })
}

/// Google and GitHub sign-ins share the model keys' store (keychain, or dev files).
struct CredentialVault(Arc<dyn sovra_providers::CredentialStore>);

impl sovra_core::secrets::SecretVault for CredentialVault {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        self.0
            .get(key)
            .map(|secret| Some(secret.0).filter(|s| !s.is_empty()))
            .map_err(|e| e.0)
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), String> {
        self.0
            .set(key, &sovra_core::models::ModelSecret(secret.to_owned()))
            .map_err(|e| e.0)
    }
    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.delete(key).map_err(|e| e.0)
    }
}

/// The keychain entry holding this computer's group device key (32 bytes, hex).
const GROUP_DEVICE_KEY: &str = "group-device-key";

/// This computer's device key: read from the credential store, or made once and kept
/// there. Groups stay off rather than keep the key anywhere less safe.
fn device_key(credentials: &dyn sovra_providers::CredentialStore, entry: &str) -> Option<[u8; 32]> {
    // A locked or damaged credential store must never rotate a remembered identity.
    let secret = credentials.get(entry).ok()?;
    if !secret.0.is_empty() {
        return sovra_core::group::DeviceId::from_hex(secret.0.trim())
            .ok()
            .map(|id| id.0);
    }
    let mut bytes = [0u8; 32];
    if getrandom::fill(&mut bytes).is_err() {
        tracing::warn!("device unavailable: no secure randomness for a device key");
        return None;
    }
    let hex = sovra_core::group::DeviceId(bytes).to_hex();
    match credentials.set(entry, &sovra_core::models::ModelSecret(hex)) {
        Ok(()) => Some(bytes),
        Err(error) => {
            tracing::warn!(%error, "device unavailable: the device key could not be kept safely");
            None
        }
    }
}

/// The group database, or the JSON files if SQLite cannot be opened, plus the
/// step that encrypts or decrypts those records with the local vault.
struct GroupWiring {
    store: Arc<dyn sovra_core::group::GroupStore>,
    more: Option<Arc<dyn sovra_core::group::GroupStores>>,
    migrate: Arc<dyn Fn(bool) -> Result<(), String> + Send + Sync>,
}

fn open_group_wiring(
    groups_dir: &std::path::Path,
    vault: &sovra_core::SharedVaultCipher,
) -> GroupWiring {
    match sovra_mesh::SqliteGroupStore::open(groups_dir, vault.clone()) {
        Ok(sqlite) => {
            let stores = sqlite.stores();
            let migrate_stores = stores.clone();
            GroupWiring {
                store: Arc::new(sqlite),
                more: Some(Arc::new(stores)),
                migrate: Arc::new(move |encrypt| {
                    migrate_stores
                        .migrate_vault(encrypt)
                        .map_err(|error| error.to_string())
                }),
            }
        }
        Err(error) => {
            tracing::warn!(%error, "sqlite group store unavailable; falling back to json");
            let files = sovra_mesh::FileGroupStores::new(groups_dir).with_vault(vault.clone());
            let migrate_files = files.clone();
            GroupWiring {
                store: Arc::new(
                    sovra_mesh::FileGroupStore::new(groups_dir).with_vault(vault.clone()),
                ),
                more: Some(Arc::new(files)),
                migrate: Arc::new(move |encrypt| {
                    migrate_files
                        .migrate_vault(encrypt)
                        .map_err(|error| error.to_string())
                }),
            }
        }
    }
}

/// Groups: the device key, where the group record lives, and how far the network
/// reaches (`SOVRA_GROUP_REACH=local` keeps it to direct, same-network connections;
/// `relay` forces every packet through a relay). The device key is read from the
/// credential store on every try, so a locked keychain that is unlocked later
/// works after Try again, without restarting.
fn group_services(
    data_dir: &std::path::Path,
    store: Arc<dyn sovra_core::group::GroupStore>,
    more: Option<Arc<dyn sovra_core::group::GroupStores>>,
) -> sovra_runtime::GroupServices {
    let credentials = credential_store(data_dir);
    // `relay` sends everything through a relay, to check a group still works on a
    // network that blocks direct connections. Anything else reaches the internet.
    let reach = match std::env::var_os("SOVRA_GROUP_REACH") {
        Some(value) if value == "local" => sovra_mesh::Reach::LocalOnly,
        Some(value) if value == "relay" => sovra_mesh::Reach::RelayOnly,
        Some(_) | None => sovra_mesh::Reach::Internet,
    };
    let groups_dir = data_dir.join("groups");
    sovra_runtime::GroupServices {
        transport: Box::new(move |relay: Option<String>| {
            let credentials = credentials.clone();
            Box::pin(async move {
                let Some(secret) = device_key(credentials.as_ref(), GROUP_DEVICE_KEY) else {
                    return Err(sovra_core::group::GroupProblem::NoKeychain);
                };
                sovra_mesh::Mesh::bind_with_relay(secret, reach, relay.as_deref())
                    .await
                    .map(|mesh| Arc::new(mesh) as Arc<dyn sovra_core::group::GroupTransport>)
                    .map_err(|error| {
                        tracing::warn!(%error, "group network could not start");
                        sovra_core::group::GroupProblem::NoNetwork
                    })
            })
        }),
        store,
        // The WhatsApp adapter owns the QR library; invite links reuse its encoder.
        qr: Some(Arc::new(sovra_whatsapp::qr_matrix)),
        helper_model: None,
        // One more slot per additional group inside `groups.db` (or JSON fallback).
        more,
        // "Use my own relay", kept for this computer whichever groups it is in.
        network: Some(groups_dir.join("network.json")),
        blobs_dir: Some(groups_dir.join("blobs")),
    }
}

/// Phone access has its own key and lifetime, independent of Groups and MCP.
/// Like Groups, the key is read from the credential store each time phone control
/// is switched on, never while the app is starting: a locked or slow keychain
/// cannot hold up the window, and one unlocked later works on the next try.
fn remote_services(data_dir: &std::path::Path) -> sovra_runtime::RemoteConfig {
    let credentials = credential_store(data_dir);
    sovra_runtime::RemoteConfig {
        directory: data_dir.join("remote-control"),
        transport: remote_transport(Arc::new(move || {
            device_key(credentials.as_ref(), "remote-control-device-key")
        })),
        qr: Arc::new(sovra_whatsapp::qr_matrix),
    }
}

/// Where a phone-control endpoint gets its device key when it is opened.
type DeviceKeySource = Arc<dyn Fn() -> Option<[u8; 32]> + Send + Sync>;

/// Phone control sits on every one of n0's public relays at once, so a phone reaches it
/// through whichever relay its network allows. `SOVRA_REMOTE_RELAY=https://…[,https://…]`
/// replaces them with relays you run (`packaging/relay`); phones follow the pairing code.
fn remote_transport(key: DeviceKeySource) -> sovra_runtime::RemoteEndpointFactory {
    let local = std::env::var_os("SOVRA_REMOTE_REACH").is_some_and(|value| value == "local");
    let relays: Vec<String> = std::env::var_os("SOVRA_REMOTE_RELAY")
        .and_then(|value| value.into_string().ok())
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|relay| !relay.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Arc::new(move |preserve| {
        let relays = relays.clone();
        let key = key.clone();
        Box::pin(async move {
            let Some(secret) = key() else {
                return Err(
                    "Sovra couldn't open this computer's keychain. Unlock it and try again."
                        .to_owned(),
                );
            };
            // `preserve` is the address a phone saved. After sleep the listener must
            // still be dialable there: same key, same relay, same direct ports.
            let endpoint = if local {
                sovra_mesh::RemoteMesh::bind_keeping(
                    secret,
                    sovra_mesh::Reach::LocalOnly,
                    preserve.as_ref(),
                )
                .await
            } else if !relays.is_empty() {
                sovra_mesh::RemoteMesh::bind_pinned_keeping(secret, &relays, preserve.as_ref())
                    .await
            } else {
                sovra_mesh::RemoteMesh::bind_keeping(
                    secret,
                    sovra_mesh::Reach::Internet,
                    preserve.as_ref(),
                )
                .await
            };
            endpoint
                .map(|endpoint| {
                    Arc::new(endpoint) as Arc<dyn sovra_core::remote_control::RemoteEndpoint>
                })
                .map_err(|error| error.to_string())
        })
    })
}

/// Where this install keeps its data. A development build with `SOVRA_DEV=1` may
/// point `SOVRA_DATA_DIR` elsewhere so two Sovra computers can run side by side
/// (each with its own device key and group); release builds always use the OS default.
fn data_directory(dirs: &directories::ProjectDirs) -> std::path::PathBuf {
    if cfg!(debug_assertions)
        && std::env::var_os("SOVRA_DEV").is_some_and(|value| value == "1")
        && let Some(dir) = std::env::var_os("SOVRA_DATA_DIR").filter(|dir| !dir.is_empty())
    {
        return std::path::PathBuf::from(dir);
    }
    dirs.data_local_dir().to_path_buf()
}

/// Where Sovra keeps its data on this computer: this copy's own folder, the
/// usual one, and the one of the second development copy. Each of them holds
/// somebody's chats and saved work, whichever copy is asking. A copy started
/// with a `SOVRA_DATA_DIR` of its own is known only to itself.
fn data_of_every_profile(
    dirs: &directories::ProjectDirs,
    data_dir: &std::path::Path,
) -> Vec<std::path::PathBuf> {
    let mut folders = vec![data_dir.to_path_buf(), dirs.data_local_dir().to_path_buf()];
    folders.extend(second_development().map(|dirs| dirs.data_local_dir().to_path_buf()));
    folders
}

fn second_development() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("com", "Sovra", "SovraHarnessSecondDevelopment")
}

/// `cargo xtask dev` sets `SOVRA_DEV`: every rebuild changes the binary's code
/// signature, which makes macOS re-prompt for the keychain password each reload.
fn credential_store(data_dir: &std::path::Path) -> Arc<dyn sovra_providers::CredentialStore> {
    if cfg!(debug_assertions) && std::env::var_os("SOVRA_DEV").is_some_and(|value| value == "1") {
        tracing::warn!("SOVRA_DEV set: model keys use plaintext dev files, not the keychain");
        Arc::new(sovra_providers::FileCredentialStore::new(
            data_dir.join("dev-credentials"),
        ))
    } else {
        Arc::new(sovra_providers::OsCredentialStore)
    }
}

// Desktop launchers often omit user-installed CLI directories from PATH.
fn ollama_programs() -> Vec<std::path::PathBuf> {
    let mut programs = vec![std::path::PathBuf::from("ollama")];
    if let Some(dirs) = directories::BaseDirs::new() {
        programs.push(dirs.home_dir().join(".local/bin/ollama"));
    }
    #[cfg(target_os = "macos")]
    programs.extend(
        [
            "/Applications/Ollama.app/Contents/Resources/ollama",
            "/opt/homebrew/bin/ollama",
            "/usr/local/bin/ollama",
        ]
        .map(std::path::PathBuf::from),
    );
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        programs.push(std::path::PathBuf::from(local).join("Programs/Ollama/ollama.exe"));
    }
    programs
}

#[cfg(test)]
mod tests {
    use super::{data_directory, data_of_every_profile, first_non_blank, second_development};

    /// An update replaces the installed app's folder; a person's data must never be
    /// inside it. Sovra keeps it in the per-user data folder on every system.
    #[test]
    fn data_lives_apart_from_the_app_an_update_replaces() {
        let dirs = directories::ProjectDirs::from("com", "Sovra", "SovraHarness").expect("home");
        let data = data_directory(&dirs);
        let executable = std::env::current_exe().expect("this executable");
        let app_folder = executable.parent().expect("its folder");
        assert!(
            !app_folder.starts_with(&data),
            "{app_folder:?} is inside {data:?}"
        );
        assert!(
            !data.starts_with(app_folder),
            "{data:?} is inside {app_folder:?}"
        );
    }

    /// A workflow is kept out of all of these, whichever copy of Sovra runs it.
    #[test]
    fn the_data_of_every_profile_is_known_to_each() {
        let dirs = directories::ProjectDirs::from("com", "Sovra", "SovraHarness").expect("home");
        let usual = dirs.data_local_dir().to_path_buf();
        let second = second_development()
            .expect("home")
            .data_local_dir()
            .to_path_buf();
        assert_ne!(usual, second);
        let elsewhere = std::path::PathBuf::from("/somewhere/else");
        for this_copy in [&usual, &second, &elsewhere] {
            let every = data_of_every_profile(&dirs, this_copy);
            for folder in [this_copy, &usual, &second] {
                assert!(every.contains(folder), "{folder:?} of {this_copy:?}");
            }
        }
    }

    #[test]
    fn an_empty_first_key_does_not_hide_the_second() {
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(first_non_blank(some("a"), some("b")), some("a"));
        assert_eq!(first_non_blank(some(""), some("b")), some("b"));
        assert_eq!(first_non_blank(some("  \t"), some("b")), some("b"));
        assert_eq!(first_non_blank(None, some("b")), some("b"));
        assert_eq!(first_non_blank(some("a"), None), some("a"));
        assert_eq!(first_non_blank(some(""), some(" ")), None);
        assert_eq!(first_non_blank(None, None), None);
    }
}
