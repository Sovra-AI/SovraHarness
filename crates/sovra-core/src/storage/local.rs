//! The built-in local databases offered under Storage.

use crate::mcp::program_id_for;

pub const SERVER_FLAG: &str = "--local-database-mcp";
/// The MCP launcher resolves this reserved name to the running Sovra executable.
pub const PROGRAM: &str = "sovra-local-database";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalDatabase {
    Sqlite,
    MySql,
}

impl LocalDatabase {
    pub const ALL: [Self; 2] = [Self::Sqlite, Self::MySql];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
            Self::MySql => "MySQL",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Sqlite => "Recommended for lists and records. Ready without a download.",
            Self::MySql => {
                "A separate database server on this computer. The first setup downloads MySQL."
            }
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::MySql => "mysql",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|database| database.slug() == slug)
    }

    pub const fn available(self) -> bool {
        match self {
            Self::Sqlite => true,
            Self::MySql => cfg!(any(
                all(
                    target_os = "linux",
                    target_arch = "x86_64",
                    target_env = "gnu"
                ),
                all(target_os = "macos", target_arch = "aarch64")
            )),
        }
    }

    pub fn args(self) -> Vec<String> {
        vec![SERVER_FLAG.into(), self.slug().into()]
    }

    pub fn service_id(self) -> String {
        program_id_for(PROGRAM, &self.args())
    }

    pub fn from_program(program: &str, args: &[String]) -> Option<Self> {
        match args {
            [flag, slug] if program == PROGRAM && flag == SERVER_FLAG => Self::from_slug(slug),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_program_only_accepts_the_exact_builtin_command_and_arguments() {
        for database in LocalDatabase::ALL {
            let mut args = database.args();
            assert_eq!(LocalDatabase::from_program(PROGRAM, &args), Some(database));
            assert_eq!(LocalDatabase::from_program("/other/program", &args), None);
            args.push("other-directory".into());
            assert_eq!(LocalDatabase::from_program(PROGRAM, &args), None);
        }
        assert_ne!(
            LocalDatabase::Sqlite.service_id(),
            LocalDatabase::MySql.service_id()
        );
    }
}
