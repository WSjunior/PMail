//! The coding agents on this machine and PMail's plugin in each (Ajustes › Agentes): found by their commands, with
//! the plugin installed and removed through them, as their own docs say to.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::prefs::Agent;
use serde::{Deserialize, Serialize};

/// An agent as Ajustes › Agentes shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub agent: Agent,
    /// Its command is on this machine.
    pub found: bool,
    /// The version of PMail's plugin installed in it, if it is.
    pub plugin: Option<String>,
}

/// What another agent runs to learn the `pmail` commands, as the skills installer takes it.
pub const OTHER: &str = "npx skills add WSjunior/PMail@pmail";

/// The agents Ajustes › Agentes lists, in its order.
pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Antigravity];

/// Where the plugin is published: this repository is its marketplace.
const MARKETPLACE: &str = "WSjunior/PMail";
/// The plugin's id in the agents that name it with its marketplace.
const PLUGIN_ID: &str = "pmail@pmail";
/// The plugin's folder, for the agents that install it from a repository's folder.
const PLUGIN_FOLDER: &str = "https://github.com/WSjunior/PMail/tree/main/plugins/pmail";

/// How long an agent's plugin list may take; past it the agent shows as found, its plugin unknown.
const LIST_WAIT: Duration = Duration::from_secs(20);
/// How long installing or removing may take: the agent downloads the plugin.
const SET_WAIT: Duration = Duration::from_mins(3);

/// The kinds of the agents' activity, in the order the day's line names them, with their words for one and many.
const KINDS: [(&str, &str, &str); 6] = [
    ("busca", "busca", "buscas"),
    ("leitura", "leitura", "leituras"),
    ("movida", "mensagem movida", "mensagens movidas"),
    ("marcada", "mensagem marcada", "mensagens marcadas"),
    ("rascunho", "rascunho", "rascunhos"),
    ("envio", "envio", "envios"),
];

/// The agent's name on screen.
#[must_use]
pub const fn name(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "Claude Code",
        Agent::Codex => "Codex",
        Agent::Antigravity => "Antigravity",
    }
}

/// The version of PMail's plugin in what `agent`'s plugin list printed as JSON, if it is installed.
#[must_use]
pub fn plugin_version(agent: Agent, listed: &str) -> Option<String> {
    let listed: serde_json::Value = serde_json::from_str(listed).ok()?;
    let (plugins, key, id) = match agent {
        Agent::Claude => (&listed, "id", PLUGIN_ID),
        Agent::Codex => (&listed["installed"], "pluginId", PLUGIN_ID),
        Agent::Antigravity => (&listed, "name", "pmail"),
    };
    plugins
        .as_array()?
        .iter()
        .find(|plugin| plugin[key] == id)
        .map(|plugin| plugin["version"].as_str().unwrap_or_default().to_owned())
}

/// The commands that install (or remove) PMail's plugin in `agent`, in order, without the program.
#[must_use]
pub fn steps(agent: Agent, install: bool) -> Vec<Vec<&'static str>> {
    match (agent, install) {
        (Agent::Claude, true) => vec![
            vec!["plugin", "marketplace", "add", MARKETPLACE],
            vec!["plugin", "install", PLUGIN_ID],
        ],
        (Agent::Claude, false) => vec![vec!["plugin", "uninstall", PLUGIN_ID]],
        (Agent::Codex, true) => vec![
            vec!["plugin", "marketplace", "add", MARKETPLACE],
            vec!["plugin", "add", PLUGIN_ID],
        ],
        (Agent::Codex, false) => vec![vec!["plugin", "remove", PLUGIN_ID]],
        (Agent::Antigravity, true) => vec![vec!["plugin", "install", PLUGIN_FOLDER]],
        (Agent::Antigravity, false) => vec![vec!["plugin", "uninstall", "pmail"]],
    }
}

/// Today's line of the agents' activity, from the totals by kind.
#[must_use]
pub fn today(totals: &[(String, u64)]) -> String {
    let said: Vec<String> = KINDS
        .iter()
        .filter_map(|(kind, one, many)| {
            let (_, n) = totals.iter().find(|(k, n)| k == kind && *n > 0)?;
            Some(crate::text::plural(*n, one, many))
        })
        .collect();
    if said.is_empty() {
        "Hoje: nenhuma atividade".into()
    } else {
        format!("Hoje: {}", said.join(", "))
    }
}

/// Each agent, whether its command is here and the plugin's version in it. Runs the agents' commands: off the UI
/// thread.
#[must_use]
pub fn look() -> Vec<Seen> {
    ALL.into_iter()
        .map(|agent| {
            let found = find(program(agent));
            let plugin = found.as_deref().and_then(|program| {
                let listed = run(program, &list(agent), LIST_WAIT).ok()?;
                plugin_version(agent, &listed)
            });
            Seen {
                agent,
                found: found.is_some(),
                plugin,
            }
        })
        .collect()
}

/// Installs PMail's plugin in `agent`, or removes it, through the agent's own command; installing also puts a
/// `pmail` command on the PATH the agent runs, when there is none. Blocks while the agent downloads it.
///
/// # Errors
/// What the agent's command said when a step failed, or that it is not here.
pub fn set(agent: Agent, install: bool) -> Result<(), String> {
    let program = find(program(agent)).ok_or_else(|| format!("o {} não está nesta máquina", name(agent)))?;
    if install {
        command_on_path()?;
    }
    for step in steps(agent, install) {
        run(&program, &step, SET_WAIT)?;
    }
    Ok(())
}

/// The command that lists `agent`'s plugins as JSON. Codex's whole list syncs every marketplace, which can take
/// minutes: it is asked about PMail's alone.
fn list(agent: Agent) -> Vec<&'static str> {
    match agent {
        Agent::Codex => vec!["plugin", "list", "--json", "--marketplace", "pmail"],
        Agent::Claude | Agent::Antigravity => vec!["plugin", "list", "--json"],
    }
}

const fn program(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "claude",
        Agent::Codex => "codex",
        Agent::Antigravity => "agy",
    }
}

/// The program `name` in the PATH, or where the agents' installers put them: a desktop launch may not have the
/// shell's PATH.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    let suffixes: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    places().into_iter().find_map(|dir| {
        suffixes
            .iter()
            .map(|suffix| dir.join(format!("{name}{suffix}")))
            .find(|path| path.is_file())
    })
}

/// The folders [`find`] looks in.
fn places() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(home) = var("HOME").or_else(|| var("USERPROFILE")) {
        dirs.extend([".local/bin", ".npm-global/bin", ".bun/bin", ".volta/bin"].map(|dir| home.join(dir)));
    }
    if cfg!(windows) {
        dirs.extend(var("APPDATA").map(|data| data.join("npm")));
        dirs.extend(var("LOCALAPPDATA").map(|data| data.join("Microsoft").join("WindowsApps")));
    } else {
        dirs.push("/usr/local/bin".into());
    }
    dirs
}

/// `agent`'s program, where [`find`] sees it.
pub(crate) fn locate(agent: Agent) -> Option<PathBuf> {
    find(program(agent))
}

/// A command for `program` with nothing on stdin and its output piped, its folder and `dirs` first on the PATH: a
/// program found outside the PATH may need its folder's neighbours (node beside an npm shim).
pub(crate) fn command(program: &Path, dirs: &[PathBuf]) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let path = std::env::var_os("PATH").unwrap_or_default();
    let first = program
        .parent()
        .map(Path::to_path_buf)
        .into_iter()
        .chain(dirs.iter().cloned());
    if let Ok(joined) = std::env::join_paths(first.chain(std::env::split_paths(&path))) {
        command.env("PATH", joined);
    }
    #[cfg(windows)]
    {
        /// `CREATE_NO_WINDOW`: no console flashes on screen.
        const NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut command, NO_WINDOW);
    }
    command
}

/// Runs `program` with `args` and what it printed; when it fails, the last line it wrote on stderr. One that takes
/// longer than `limit` is stopped.
fn run(program: &Path, args: &[&str], limit: Duration) -> Result<String, String> {
    let mut command = command(program, &[]);
    command.args(args);
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    // Each pipe is drained on its own thread, so a full one never holds the program up.
    let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    );
    let until = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("não respondeu em {} s", limit.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() {
        return Ok(out);
    }
    Err(last_line(&err).map_or_else(|| format!("falhou ({status})"), str::to_owned))
}

/// The last line of `text` with something on it: where a program says why it failed.
pub(crate) fn last_line(text: &str) -> Option<&str> {
    text.lines().rev().map(str::trim).find(|line| !line.is_empty())
}

/// Puts a `pmail` command that runs this binary where the agents' shells find it, unless one is there: a link in
/// `~/.local/bin` on Linux, a `pmail.cmd` in the user's `WindowsApps` (on the PATH by default) on Windows.
fn command_on_path() -> Result<(), String> {
    if find("pmail").is_some() {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|error| format!("o PMail não se achou ({error})"))?;
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    #[cfg(windows)]
    {
        let dir = var("LOCALAPPDATA")
            .ok_or("sem LOCALAPPDATA")?
            .join("Microsoft")
            .join("WindowsApps");
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        std::fs::write(dir.join("pmail.cmd"), format!("@\"{}\" %*\r\n", exe.display()))
            .map_err(|error| format!("o comando pmail não foi criado ({error})"))
    }
    #[cfg(not(windows))]
    {
        let dir = var("HOME").ok_or("sem HOME")?.join(".local").join("bin");
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        std::os::unix::fs::symlink(&exe, dir.join("pmail"))
            .map_err(|error| format!("o comando pmail não foi criado ({error})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_lists_the_plugin_by_its_id() {
        let listed = r#"[{"id":"other@x","version":"2.0.0"},{"id":"pmail@pmail","version":"0.1.0","enabled":true}]"#;

        assert_eq!(plugin_version(Agent::Claude, listed).as_deref(), Some("0.1.0"));
    }

    #[test]
    fn codex_lists_the_plugin_among_the_installed() {
        let listed = r#"{"installed":[{"pluginId":"pmail@pmail","version":"0.1.0","installed":true}],"available":[]}"#;

        assert_eq!(plugin_version(Agent::Codex, listed).as_deref(), Some("0.1.0"));
    }

    #[test]
    fn antigravity_lists_the_plugin_by_its_name() {
        let listed = r#"[{"name":"pmail","enabled":true,"version":"0.1.0","skills":["pmail"]}]"#;

        assert_eq!(plugin_version(Agent::Antigravity, listed).as_deref(), Some("0.1.0"));
    }

    #[test]
    fn a_list_without_the_plugin_has_none() {
        assert_eq!(
            plugin_version(Agent::Claude, r#"[{"id":"other@x","version":"1"}]"#),
            None
        );
    }

    #[test]
    fn claude_installs_from_the_repositorys_marketplace() {
        assert_eq!(
            steps(Agent::Claude, true),
            [
                vec!["plugin", "marketplace", "add", "WSjunior/PMail"],
                vec!["plugin", "install", "pmail@pmail"]
            ]
        );
    }

    #[test]
    fn antigravity_removes_the_plugin_by_its_name() {
        assert_eq!(steps(Agent::Antigravity, false), [vec!["plugin", "uninstall", "pmail"]]);
    }

    #[test]
    fn todays_activity_reads_as_the_settings_say_it() {
        let totals = [
            ("busca".to_owned(), 3),
            ("movida".to_owned(), 14),
            ("rascunho".to_owned(), 1),
        ];

        assert_eq!(today(&totals), "Hoje: 3 buscas, 14 mensagens movidas, 1 rascunho");
    }

    #[test]
    fn a_day_without_activity_says_so() {
        assert_eq!(today(&[]), "Hoje: nenhuma atividade");
    }
}
