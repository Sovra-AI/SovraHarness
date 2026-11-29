//! Formatters that run after the Code helper edits or writes a file, as `OpenCode`
//! runs them: off unless the project's `opencode.json` turns them on, chosen by file
//! extension from `OpenCode`'s built-in table in its order, and only when the tool is
//! actually present (on `PATH`, declared as a dependency, or configured by a marker
//! file). Pure data and selection here; the runtime probes the machine and runs the
//! command.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// How the runtime finds out whether a built-in formatter applies to this project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detection {
    /// The program is on `PATH`.
    OnPath(&'static str),
    /// One of `markers` exists in the folder or an ancestor up to the project root, and
    /// the program is on `PATH`.
    MarkerAndPath {
        markers: &'static [&'static str],
        program: &'static str,
    },
    /// A `package.json` up to the root lists `dependency`; the program is the package's
    /// binary (`node_modules/.bin/<binary>`).
    NodeDependency {
        dependency: &'static str,
        binary: &'static str,
    },
    /// A `composer.json` up to the root requires `package`; the command is the vendored
    /// binary.
    ComposerDependency { package: &'static str },
    /// `ruff`: on `PATH`, and either a ruff config (`ruff.toml`, `.ruff.toml`, or a
    /// `pyproject.toml` with `[tool.ruff]`) or a dependency file mentioning `ruff`.
    Ruff,
    /// The program is on `PATH` and `program args` prints `expects` in its first line.
    HelpProbe {
        program: &'static str,
        args: &'static [&'static str],
        expects: &'static [&'static str],
    },
}

/// One of `OpenCode`'s built-in formatters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinFormatter {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    /// The command with `$FILE` where the file path goes. For detections that resolve
    /// the program themselves (`NodeDependency`, `ComposerDependency`) the first
    /// element is replaced by the resolved binary.
    pub command: &'static [&'static str],
    pub environment: &'static [(&'static str, &'static str)],
    pub detection: Detection,
}

const JS_LIKE: &[&str] = &[
    ".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts", ".html", ".htm", ".css", ".scss",
    ".sass", ".less", ".vue", ".svelte", ".json", ".jsonc", ".yaml", ".yml", ".toml", ".xml",
    ".md", ".mdx", ".graphql", ".gql",
];

const fn on_path(
    name: &'static str,
    extensions: &'static [&'static str],
    command: &'static [&'static str],
) -> BuiltinFormatter {
    BuiltinFormatter {
        name,
        extensions,
        command,
        environment: &[],
        detection: Detection::OnPath(name),
    }
}

/// `OpenCode`'s table, in its order: the first applicable formatter for an extension
/// runs.
pub const BUILTIN_FORMATTERS: &[BuiltinFormatter] = &[
    on_path("gofmt", &[".go"], &["gofmt", "-w", "$FILE"]),
    on_path(
        "mix",
        &[".ex", ".exs", ".eex", ".heex", ".leex", ".neex", ".sface"],
        &["mix", "format", "$FILE"],
    ),
    BuiltinFormatter {
        name: "oxfmt",
        extensions: &[".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts"],
        command: &["oxfmt", "$FILE"],
        environment: &[("BUN_BE_BUN", "1")],
        detection: Detection::NodeDependency {
            dependency: "oxfmt",
            binary: "oxfmt",
        },
    },
    BuiltinFormatter {
        name: "prettier",
        extensions: JS_LIKE,
        command: &["prettier", "--write", "$FILE"],
        environment: &[("BUN_BE_BUN", "1")],
        detection: Detection::NodeDependency {
            dependency: "prettier",
            binary: "prettier",
        },
    },
    BuiltinFormatter {
        name: "biome",
        extensions: JS_LIKE,
        command: &["biome", "format", "--write", "$FILE"],
        environment: &[("BUN_BE_BUN", "1")],
        detection: Detection::MarkerAndPath {
            markers: &["biome.json", "biome.jsonc"],
            program: "biome",
        },
    },
    on_path("zig", &[".zig", ".zon"], &["zig", "fmt", "$FILE"]),
    BuiltinFormatter {
        name: "clang-format",
        extensions: &[
            ".c", ".cc", ".cpp", ".cxx", ".c++", ".h", ".hh", ".hpp", ".hxx", ".h++", ".ino", ".C",
            ".H",
        ],
        command: &["clang-format", "-i", "$FILE"],
        environment: &[],
        detection: Detection::MarkerAndPath {
            markers: &[".clang-format"],
            program: "clang-format",
        },
    },
    on_path("ktlint", &[".kt", ".kts"], &["ktlint", "-F", "$FILE"]),
    BuiltinFormatter {
        name: "ruff",
        extensions: &[".py", ".pyi"],
        command: &["ruff", "format", "$FILE"],
        environment: &[],
        detection: Detection::Ruff,
    },
    BuiltinFormatter {
        name: "air",
        extensions: &[".R"],
        command: &["air", "format", "$FILE"],
        environment: &[],
        detection: Detection::HelpProbe {
            program: "air",
            args: &["--help"],
            expects: &["R language", "formatter"],
        },
    },
    BuiltinFormatter {
        name: "uv",
        extensions: &[".py", ".pyi"],
        command: &["uv", "format", "--", "$FILE"],
        environment: &[],
        detection: Detection::HelpProbe {
            program: "uv",
            args: &["format", "--help"],
            expects: &[],
        },
    },
    on_path(
        "rubocop",
        &[".rb", ".rake", ".gemspec", ".ru"],
        &["rubocop", "--autocorrect", "$FILE"],
    ),
    on_path(
        "standardrb",
        &[".rb", ".rake", ".gemspec", ".ru"],
        &["standardrb", "--fix", "$FILE"],
    ),
    on_path(
        "htmlbeautifier",
        &[".erb", ".html.erb"],
        &["htmlbeautifier", "$FILE"],
    ),
    on_path("dart", &[".dart"], &["dart", "format", "$FILE"]),
    BuiltinFormatter {
        name: "ocamlformat",
        extensions: &[".ml", ".mli"],
        command: &["ocamlformat", "-i", "$FILE"],
        environment: &[],
        detection: Detection::MarkerAndPath {
            markers: &[".ocamlformat"],
            program: "ocamlformat",
        },
    },
    on_path(
        "terraform",
        &[".tf", ".tfvars"],
        &["terraform", "fmt", "$FILE"],
    ),
    on_path(
        "latexindent",
        &[".tex"],
        &["latexindent", "-w", "-s", "$FILE"],
    ),
    on_path("gleam", &[".gleam"], &["gleam", "format", "$FILE"]),
    on_path("shfmt", &[".sh", ".bash"], &["shfmt", "-w", "$FILE"]),
    on_path("nixfmt", &[".nix"], &["nixfmt", "$FILE"]),
    on_path("rustfmt", &[".rs"], &["rustfmt", "$FILE"]),
    BuiltinFormatter {
        name: "pint",
        extensions: &[".php"],
        command: &["./vendor/bin/pint", "$FILE"],
        environment: &[],
        detection: Detection::ComposerDependency {
            package: "laravel/pint",
        },
    },
    on_path("ormolu", &[".hs"], &["ormolu", "-i", "$FILE"]),
    on_path(
        "cljfmt",
        &[".clj", ".cljs", ".cljc", ".edn"],
        &["cljfmt", "fix", "--quiet", "$FILE"],
    ),
    on_path("dfmt", &[".d"], &["dfmt", "-i", "$FILE"]),
];

/// One `formatter` entry from `opencode.json`: switch a built-in off, or change its
/// command, environment or extensions; an unknown name defines a new formatter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatterOverride {
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub command: Option<Vec<String>>,
    #[serde(default)]
    pub environment: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub extensions: Option<Vec<String>>,
}

/// The project's `formatter` setting. `OpenCode` v2 formats only when it is turned on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormatterConfig {
    pub enabled: bool,
    pub overrides: BTreeMap<String, FormatterOverride>,
}

/// A formatter after the project's overrides: a command to run with `$FILE`, and how to
/// decide whether it applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Formatter {
    pub name: String,
    pub extensions: Vec<String>,
    pub command: Vec<String>,
    pub environment: BTreeMap<String, String>,
    /// `None` for a configured command, which runs whenever its extensions match.
    pub detection: Option<Detection>,
}

/// The formatters that may run on `file_name` in `OpenCode`'s order, with the project's
/// overrides applied: disabled ones are dropped, a configured `command` replaces the
/// built-in detection, and names the table doesn't know are added after it. Empty when
/// formatting is off.
pub fn formatters_for(config: &FormatterConfig, file_name: &str) -> Vec<Formatter> {
    if !config.enabled {
        return Vec::new();
    }
    let mut known = Vec::new();
    let mut result: Vec<Formatter> = BUILTIN_FORMATTERS
        .iter()
        .filter_map(|builtin| {
            known.push(builtin.name);
            let over = config.overrides.get(builtin.name);
            if over.is_some_and(|over| over.disabled) {
                return None;
            }
            let extensions: Vec<String> = over
                .and_then(|over| over.extensions.clone())
                .unwrap_or_else(|| builtin.extensions.iter().map(|e| (*e).to_owned()).collect());
            let configured = over.and_then(|over| over.command.clone());
            Some(Formatter {
                name: builtin.name.to_owned(),
                extensions,
                command: configured
                    .clone()
                    .unwrap_or_else(|| builtin.command.iter().map(|a| (*a).to_owned()).collect()),
                environment: over
                    .and_then(|over| over.environment.clone())
                    .unwrap_or_else(|| {
                        builtin
                            .environment
                            .iter()
                            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                            .collect()
                    }),
                detection: if configured.is_some() {
                    None
                } else {
                    Some(builtin.detection.clone())
                },
            })
        })
        .collect();
    for (name, over) in &config.overrides {
        if known.contains(&name.as_str()) || over.disabled {
            continue;
        }
        let Some(command) = &over.command else {
            continue;
        };
        result.push(Formatter {
            name: name.clone(),
            extensions: over.extensions.clone().unwrap_or_default(),
            command: command.clone(),
            environment: over.environment.clone().unwrap_or_default(),
            detection: None,
        });
    }
    result.retain(|formatter| {
        formatter
            .extensions
            .iter()
            .any(|extension| matches_extension(file_name, extension))
    });
    result
}

/// `OpenCode` compares `path.extname`, so `.html.erb` is matched by its full suffix
/// here as well as `.erb`.
fn matches_extension(file_name: &str, extension: &str) -> bool {
    file_name.ends_with(extension) && file_name.len() > extension.len()
}

/// The command line for `file` (an absolute path), `$FILE` filled in. `program`
/// replaces the first word when the detection resolved one (a `node_modules/.bin`
/// binary, for instance).
pub fn command_line(formatter: &Formatter, program: Option<&str>, file: &str) -> Vec<String> {
    formatter
        .command
        .iter()
        .enumerate()
        .map(|(index, word)| {
            if index == 0
                && let Some(program) = program
            {
                program.to_owned()
            } else {
                word.replace("$FILE", file)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        BUILTIN_FORMATTERS, Detection, Formatter, FormatterConfig, FormatterOverride, command_line,
        formatters_for,
    };

    fn on() -> FormatterConfig {
        FormatterConfig {
            enabled: true,
            overrides: BTreeMap::default(),
        }
    }

    #[test]
    fn formatting_is_off_unless_the_project_turns_it_on() {
        assert_eq!(
            formatters_for(&FormatterConfig::default(), "src/main.rs"),
            Vec::<Formatter>::new()
        );
        let names: Vec<_> = formatters_for(&on(), "src/main.rs")
            .iter()
            .map(|f| f.name.clone())
            .collect();
        assert_eq!(names, ["rustfmt"]);
    }

    #[test]
    fn the_table_keeps_opencodes_order_and_every_entry_has_a_file_slot() {
        let names: Vec<_> = BUILTIN_FORMATTERS.iter().map(|f| f.name).collect();
        assert_eq!(names.len(), 26);
        assert_eq!(&names[..5], &["gofmt", "mix", "oxfmt", "prettier", "biome"]);
        assert_eq!(names[names.len() - 1], "dfmt");
        for formatter in BUILTIN_FORMATTERS {
            assert!(formatter.command.contains(&"$FILE"), "{}", formatter.name);
            assert!(!formatter.extensions.is_empty(), "{}", formatter.name);
        }
        let ts: Vec<_> = formatters_for(&on(), "app/index.ts")
            .iter()
            .map(|f| f.name.clone())
            .collect();
        assert_eq!(ts, ["oxfmt", "prettier", "biome"]);
        let py: Vec<_> = formatters_for(&on(), "x.py")
            .iter()
            .map(|f| f.name.clone())
            .collect();
        assert_eq!(py, ["ruff", "uv"]);
        assert_eq!(formatters_for(&on(), "notes.txt"), Vec::<Formatter>::new());
    }

    #[test]
    fn overrides_disable_replace_or_add_formatters() {
        let mut config = on();
        config.overrides.insert(
            "prettier".into(),
            FormatterOverride {
                disabled: true,
                ..Default::default()
            },
        );
        config.overrides.insert(
            "biome".into(),
            FormatterOverride {
                command: Some(vec![
                    "npx".into(),
                    "biome".into(),
                    "format".into(),
                    "$FILE".into(),
                ]),
                ..Default::default()
            },
        );
        config.overrides.insert(
            "mytool".into(),
            FormatterOverride {
                command: Some(vec!["mytool".into(), "$FILE".into()]),
                extensions: Some(vec![".ts".into()]),
                ..Default::default()
            },
        );
        config.overrides.insert(
            "no-command".into(),
            FormatterOverride {
                extensions: Some(vec![".ts".into()]),
                ..Default::default()
            },
        );
        let found = formatters_for(&config, "app/index.ts");
        let names: Vec<_> = found.iter().map(|f| f.name.clone()).collect();
        assert_eq!(names, ["oxfmt", "biome", "mytool"]);
        assert_eq!(
            found[1].detection, None,
            "a configured command needs no probe"
        );
        assert_eq!(
            found[0].detection,
            Some(Detection::NodeDependency {
                dependency: "oxfmt",
                binary: "oxfmt"
            })
        );
        assert_eq!(
            command_line(&found[1], None, "/p/app/index.ts"),
            ["npx", "biome", "format", "/p/app/index.ts"]
        );
        assert_eq!(
            command_line(&found[0], Some("/p/node_modules/.bin/oxfmt"), "/p/a.ts"),
            ["/p/node_modules/.bin/oxfmt", "/p/a.ts"]
        );
    }

    #[test]
    fn extensions_match_the_whole_suffix() {
        let erb: Vec<_> = formatters_for(&on(), "views/show.html.erb")
            .iter()
            .map(|f| f.name.clone())
            .collect();
        assert_eq!(erb, ["htmlbeautifier"]);
        assert!(
            formatters_for(&on(), ".rs").is_empty(),
            "a bare extension is no file"
        );
    }
}
