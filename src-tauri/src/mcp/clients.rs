//! One-click setup of the AI clients that read their MCP servers from a file (design
//! `mcp-server.md` §11): adds the `cutframe` server to the client's own per-user configuration.
//!
//! Those files belong to other programs, so everything else in them stays as it is: JSON is edited
//! as text around our entry, TOML with a format-preserving editor. A file that cannot be read as
//! expected is left alone.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use toml_edit::{DocumentMut, Item, Table, value};

use crate::ipc::IpcError;
use crate::ipc::types::{AiClient, AiClientState};

const SERVER: &str = "cutframe";
const ARG: &str = "--mcp";
/// `generate_captions` and `export_video` may wait up to 300 s (`waitSec`). Codex gives up after
/// 60 s and Antigravity after 180 s unless told otherwise.
const TOOL_TIMEOUT_SECONDS: i64 = 330;

const ALL: [AiClient; 5] = [
    AiClient::Codex,
    AiClient::Cursor,
    AiClient::Antigravity,
    AiClient::GeminiCli,
    AiClient::Grok,
];

/// Where the clients keep their settings.
#[derive(Debug, Clone)]
pub struct ClientHome {
    home: PathBuf,
    codex: PathBuf,
}

impl ClientHome {
    /// The user's home folder; in the e2e build a folder of the test run, so a test never touches
    /// the settings of the programs on this computer.
    pub fn resolve() -> Result<Self, IpcError> {
        let e2e = crate::e2e::data_dir(std::env::var_os(crate::e2e::DATA_DIR_ENV).as_deref());
        if let Some(root) = e2e {
            return Ok(Self::at(root.join("home")));
        }
        let home = dirs::home_dir()
            .ok_or_else(|| IpcError::Unavailable("the home folder is unknown".into()))?;
        let mut clients = Self::at(home);
        if let Some(codex) = std::env::var_os("CODEX_HOME").filter(|dir| !dir.is_empty()) {
            clients.codex = PathBuf::from(codex);
        }
        Ok(clients)
    }

    fn at(home: PathBuf) -> Self {
        let codex = home.join(".codex");
        Self { home, codex }
    }

    fn config(&self, client: AiClient) -> PathBuf {
        match client {
            // Shared by the ChatGPT desktop app, the Codex CLI and the Codex IDE extension.
            AiClient::Codex => self.codex.join("config.toml"),
            AiClient::Cursor => self.home.join(".cursor").join("mcp.json"),
            // Shared by the Antigravity app, IDE and CLI.
            AiClient::Antigravity => self
                .home
                .join(".gemini")
                .join("config")
                .join("mcp_config.json"),
            AiClient::GeminiCli => self.home.join(".gemini").join("settings.json"),
            AiClient::Grok => self.home.join(".grok").join("config.toml"),
        }
    }

    /// Whether the client has left its settings on this computer. Only a hint for the user: the
    /// configuration is just as good for a client installed later.
    fn detected(&self, client: AiClient) -> bool {
        match client {
            // `.gemini` itself is also there with Antigravity alone.
            AiClient::GeminiCli => self.config(client).is_file(),
            AiClient::Antigravity => {
                let gemini = self.home.join(".gemini");
                gemini.join("antigravity").is_dir() || gemini.join("config").is_dir()
            }
            AiClient::Codex | AiClient::Cursor | AiClient::Grok => {
                self.config(client).parent().is_some_and(Path::is_dir)
            }
        }
    }

    fn state(&self, client: AiClient, exe: &str) -> AiClientState {
        let path = self.config(client);
        AiClientState {
            client,
            detected: self.detected(client),
            connected: read(&path).is_ok_and(|text| is_connected(client, &text, exe)),
            config_path: path.to_string_lossy().into_owned(),
        }
    }

    pub fn states(&self, exe: &str) -> Vec<AiClientState> {
        ALL.iter().map(|client| self.state(*client, exe)).collect()
    }

    /// Adds or refreshes our server in the client's configuration.
    pub fn connect(&self, client: AiClient, exe: &str) -> Result<AiClientState, IpcError> {
        let detected = self.detected(client);
        let path = self.config(client);
        let text = read(&path).map_err(|err| match err.kind() {
            io::ErrorKind::InvalidData => invalid(&path, &err),
            _ => IpcError::io(&err),
        })?;
        let edited = if is_toml(client) {
            edit_toml(&text, client, exe)
        } else {
            edit_json(&text, client, exe)
        }
        .map_err(|reason| invalid(&path, &reason))?;
        if edited != text {
            write(&path, &edited).map_err(|err| IpcError::io(&err))?;
        }
        Ok(AiClientState {
            // Our own new folder does not mean that the client is there.
            detected,
            ..self.state(client, exe)
        })
    }
}

fn is_toml(client: AiClient) -> bool {
    matches!(client, AiClient::Codex | AiClient::Grok)
}

fn invalid(path: &Path, reason: &dyn std::fmt::Display) -> IpcError {
    IpcError::InvalidClientConfig(format!("{}: {reason}", path.display()))
}

/// The file's text; empty when there is no file yet.
fn read(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

fn write(path: &Path, text: &str) -> io::Result<()> {
    // Through a link (settings kept in a dotfiles folder) to the file itself.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(unix)]
    let permissions = fs::metadata(&path).ok().map(|meta| meta.permissions());
    crate::project_file::write_project_file(&path, text, None)?;
    // The file was replaced by a new one, and it may hold another server's keys.
    #[cfg(unix)]
    if let Some(permissions) = permissions {
        fs::set_permissions(&path, permissions)?;
    }
    Ok(())
}

fn is_connected(client: AiClient, text: &str, exe: &str) -> bool {
    if is_toml(client) {
        let Ok(doc) = text.parse::<DocumentMut>() else {
            return false;
        };
        let Some(server) = doc
            .get("mcp_servers")
            .and_then(|servers| servers.get(SERVER))
        else {
            return false;
        };
        let args = server.get("args").and_then(Item::as_array);
        server.get("command").and_then(Item::as_str) == Some(exe)
            && args.is_some_and(|args| args.iter().map(|arg| arg.as_str()).eq([Some(ARG)]))
            && server.get("enabled").and_then(Item::as_bool) != Some(false)
    } else {
        let config: Value = serde_json::from_str(without_bom(text)).unwrap_or_default();
        let server = &config["mcpServers"][SERVER];
        server["command"] == exe && server["args"] == json!([ARG]) && server["disabled"] != true
    }
}

fn edit_toml(text: &str, client: AiClient, exe: &str) -> Result<String, String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|err: toml_edit::TomlError| err.to_string())?;
    let servers = doc.entry("mcp_servers").or_insert_with(|| {
        // Only `[mcp_servers.cutframe]` is written, without an empty `[mcp_servers]` above it.
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    let server = servers
        .as_table_like_mut()
        .ok_or("mcp_servers is not a table")?
        .entry(SERVER)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or("mcp_servers.cutframe is not a table")?;
    server.insert("command", value(exe));
    server.insert("args", value(toml_edit::Array::from_iter([ARG])));
    if server.get("enabled").and_then(Item::as_bool) == Some(false) {
        server.remove("enabled");
    }
    if client == AiClient::Codex && !server.contains_key("tool_timeout_sec") {
        server.insert("tool_timeout_sec", value(TOOL_TIMEOUT_SECONDS));
    }
    Ok(doc.to_string())
}

fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Puts our server into `mcpServers` and leaves every other character of the file as it was.
fn edit_json(text: &str, client: AiClient, exe: &str) -> Result<String, String> {
    if without_bom(text).trim().is_empty() {
        let server = json_server(Map::new(), client, exe);
        let config = json!({ "mcpServers": { SERVER: server } });
        return Ok(format!("{config:#}\n"));
    }
    let root = members(without_bom(text))?;
    let Some(servers) = root.get("mcpServers") else {
        let server = json_server(Map::new(), client, exe);
        return Ok(insert_first(
            text,
            0,
            root.is_empty(),
            "mcpServers",
            &json!({ SERVER: server }),
            1,
        ));
    };
    let entries = members(servers.get())?;
    let Some(old) = entries.get(SERVER) else {
        let server = json_server(Map::new(), client, exe);
        let at = offset(text, servers.get());
        return Ok(insert_first(
            text,
            at,
            entries.is_empty(),
            SERVER,
            &server,
            2,
        ));
    };
    let current = serde_json::from_str(old.get()).map_err(|err| err.to_string())?;
    let at = offset(text, old.get());
    let new = indented(&json_server(current, client, exe), 2);
    let end = at + old.get().len();
    Ok(format!("{}{new}{}", &text[..at], &text[end..]))
}

/// The members of a JSON object, as slices of `text`.
fn members(text: &str) -> Result<BTreeMap<String, &RawValue>, String> {
    serde_json::from_str(text).map_err(|err| err.to_string())
}

/// Where `part`, a slice of `text`, starts in it.
fn offset(text: &str, part: &str) -> usize {
    part.as_ptr() as usize - text.as_ptr() as usize
}

/// Our entry on top of what the user has already set in it (environment, chosen tools).
fn json_server(mut server: Map<String, Value>, client: AiClient, exe: &str) -> Value {
    server.insert("command".into(), exe.into());
    server.insert("args".into(), json!([ARG]));
    server.remove("disabled");
    match client {
        AiClient::Cursor => {
            server.insert("type".into(), "stdio".into());
        }
        AiClient::Antigravity => {
            server
                .entry("timeoutSeconds")
                .or_insert_with(|| TOOL_TIMEOUT_SECONDS.into());
        }
        AiClient::Codex | AiClient::GeminiCli | AiClient::Grok => {}
    }
    Value::Object(server)
}

/// Adds `"key": value` as the first member of the object that starts at or after `from`.
fn insert_first(
    text: &str,
    from: usize,
    empty: bool,
    key: &str,
    value: &Value,
    depth: usize,
) -> String {
    let brace = from + text[from..].find('{').map_or(0, |at| at + 1);
    let indent = "  ".repeat(depth);
    let after = if empty {
        format!("\n{}", "  ".repeat(depth - 1))
    } else {
        ",".to_owned()
    };
    let value = indented(value, depth);
    let rest = if empty {
        text[brace..].trim_start()
    } else {
        &text[brace..]
    };
    format!(
        "{}\n{indent}\"{key}\": {value}{after}{rest}",
        &text[..brace]
    )
}

fn indented(value: &Value, depth: usize) -> String {
    format!("{value:#}").replace('\n', &format!("\n{}", "  ".repeat(depth)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Users\Zażółć\Cutframe\cutframe.exe";

    fn setup(client: AiClient, text: &str) -> (tempfile::TempDir, ClientHome, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let home = ClientHome::at(dir.path().to_path_buf());
        let path = home.config(client);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        (dir, home, path)
    }

    /// Connects over `text` and returns the new file.
    fn connect(client: AiClient, text: &str) -> String {
        let (_dir, home, path) = setup(client, text);
        let state = home.connect(client, EXE).unwrap();
        assert!(state.connected && state.detected, "{state:?}");
        let new = fs::read_to_string(&path).unwrap();
        home.connect(client, EXE).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), new, "a second click");
        new
    }

    #[test]
    fn every_client_connects_without_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let home = ClientHome::at(dir.path().to_path_buf());
        for before in home.states(EXE) {
            assert!(!before.detected && !before.connected);
            let after = home.connect(before.client, EXE).unwrap();
            assert!(after.connected && !after.detected);
        }
        assert!(home.states(EXE).iter().all(|state| state.connected));
        // Another installation of Cutframe is not this one.
        assert!(home.states("other.exe").iter().all(|s| !s.connected));
    }

    #[test]
    fn json_keeps_every_other_character() {
        // Antigravity creates an empty file.
        let fresh = connect(AiClient::Antigravity, "");
        let config: Value = serde_json::from_str(&fresh).unwrap();
        assert_eq!(config["mcpServers"]["cutframe"]["timeoutSeconds"], 330);

        let text = "\u{feff}{\r\n\t\"z\": 1.50,\r\n\t\"a\": {\"mcpServers\": {}}\r\n}\r\n";
        let new = connect(AiClient::GeminiCli, text);
        assert!(new.starts_with("\u{feff}{\n  \"mcpServers\": {\n    \"cutframe\""));
        assert!(new.ends_with(&text[4..]), "{new}");

        let text = r#"{"mcpServers": { "b": {"command": "x"}, "a": {} }, "k": [ 1 ]}"#;
        let new = connect(AiClient::Cursor, text);
        assert!(new.starts_with("{\"mcpServers\": {\n    \"cutframe\": {"));
        assert!(new.ends_with(r#"}, "b": {"command": "x"}, "a": {} }, "k": [ 1 ]}"#));

        let new = connect(AiClient::Cursor, "{ \"mcpServers\": { } }");
        assert!(new.ends_with("}\n  } }"), "{new}");
        connect(AiClient::Cursor, "{}");
    }

    #[test]
    fn json_refreshes_our_entry_and_keeps_its_settings() {
        let text = r#"{"mcpServers": {"cutframe": {"command": "old.exe", "disabled": true, "env": {"A": "1"}, "timeoutSeconds": 9}, "b": {}}}"#;
        let new = connect(AiClient::Antigravity, text);
        let server = &serde_json::from_str::<Value>(&new).unwrap()["mcpServers"]["cutframe"];
        assert_eq!(
            *server,
            json!({ "command": EXE, "args": ["--mcp"], "env": { "A": "1" }, "timeoutSeconds": 9 })
        );
        assert!(new.ends_with(r#", "b": {}}}"#));
    }

    #[test]
    fn toml_keeps_comments_and_other_servers() {
        let text = "# mine\nmodel = \"x\" # why\n\n[mcp_servers.docs]\nurl = \"https://e.x\"\n\n[tui]\na = 1\n";
        let new = connect(AiClient::Codex, text);
        for line in text.lines() {
            assert!(new.lines().any(|l| l == line), "{line} in {new}");
        }
        assert!(new.contains("[mcp_servers.cutframe]\n"));
        assert!(new.contains("tool_timeout_sec = 330"));

        let fresh = connect(AiClient::Grok, "");
        assert!(fresh.starts_with("[mcp_servers.cutframe]\n"), "{fresh}");
        assert!(!fresh.contains("tool_timeout_sec"));
        connect(AiClient::Grok, "mcp_servers = { docs = { url = \"u\" } }\n");

        let old = "[mcp_servers.cutframe]\ncommand = \"old\"\nenabled = false\ntool_timeout_sec = 9\n[mcp_servers.cutframe.env]\nA = \"1\"\n";
        let new = connect(AiClient::Codex, old);
        assert!(new.contains("tool_timeout_sec = 9") && new.contains("A = \"1\""));
    }

    #[test]
    fn a_file_we_cannot_read_is_left_alone() {
        for (client, text) in [
            (AiClient::Cursor, "{ // a comment\n \"mcpServers\": {} }"),
            (AiClient::Cursor, "[]"),
            (AiClient::Antigravity, r#"{"mcpServers": []}"#),
            (AiClient::Codex, "mcp_servers = 1"),
            (AiClient::Codex, "not toml"),
        ] {
            let (_dir, home, path) = setup(client, text);
            let result = home.connect(client, EXE);
            assert!(
                matches!(result, Err(IpcError::InvalidClientConfig(_))),
                "{text}: {result:?}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        }
    }
}
