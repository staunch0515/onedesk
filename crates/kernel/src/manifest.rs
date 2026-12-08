//! Plugin packages: `<plugins>/<id>/<version>/manifest.json` (manifest v2, week-1 subset, D267).
//! Validation is strict: unknown or missing fields, a wrong `apiVersion`, an id or version that
//! does not match its folder, dangling references — the package is not loaded.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use onedesk_protocol::{ActionRole, JsonMap, Label, TreeSource};
use serde::Deserialize;

use crate::pipeline::KindRule;
use crate::store::TREE_RESOURCES;

/// Kernel names a manifest may reference with their full name.
pub const KERNEL_COMMANDS: &[&str] = &["plugin.grantFolder", "node.newGroup"];
pub const KERNEL_TREES: &[&str] = &[TREE_RESOURCES];

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub api_version: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub icon: String,
    pub main: String,
    #[serde(default)]
    pub requires: Requires,
    #[serde(default)]
    pub contributes: Contributes,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub homepage: String,
    /// Versions whose data this one can take over (semver range, §7.6).
    #[serde(default)]
    pub upgrades_from: Option<String>,
    /// Round 7 (D342): `[{ "id", "version" }]`, checked by hand (`badDepends`); see `deps`.
    #[serde(default, rename = "depends")]
    pub depends_raw: Option<serde_json::Value>,
    /// Round 7 (D342): `{ "kinds": [{ "id", "actions", "read" }] }` (`badExports`); see `exported`.
    #[serde(default, rename = "exports")]
    pub exports_raw: Option<serde_json::Value>,
    /// Round 16 (X13): what else activates the plugin besides being used (`ACTIVATIONS`).
    #[serde(default)]
    pub activation: Vec<String>,
    /// Round 18 (X15): `{ "<interface>": { "actions": [...], "kind": "<own kind>" } }`
    /// (`badImplements`); see `implements`.
    #[serde(default, rename = "implements")]
    pub implements_raw: Option<serde_json::Value>,
    /// Round 18 (X15): `["<interface>", ...]` (`badImplements`); see `uses`.
    #[serde(default, rename = "uses")]
    pub uses_raw: Option<serde_json::Value>,
    /// The validated `implements`, by interface name.
    #[serde(skip)]
    pub implements: BTreeMap<String, Implements>,
    /// The validated `uses`.
    #[serde(skip)]
    pub uses: Vec<String>,
    /// The validated `depends`.
    #[serde(skip)]
    pub deps: Vec<Depend>,
    /// The validated `exports.kinds`.
    #[serde(skip)]
    pub exported: Vec<ExportKind>,
    /// Round 8 (D356): the validated `exports.trees` — short names of its own stored trees.
    #[serde(skip)]
    pub exported_trees: Vec<String>,
    /// Round 8 (D357): the validated `exports.pages` — short names of its own pages.
    #[serde(skip)]
    pub exported_pages: Vec<String>,
    /// Round 15 (D413): the validated `exports.actions` — ids of its own actions that plugins
    /// depending on it may call (`host.actions.call`).
    #[serde(skip)]
    pub exported_actions: Vec<String>,
    /// Round 11 (D379): the validated `contributes.languages`.
    #[serde(skip)]
    pub languages: Vec<LanguageDecl>,
}

/// Round 18 (X15): what a plugin offers for one interface (the kernel only compares names).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Implements {
    /// Exported actions the interface needs.
    pub actions: Vec<String>,
    /// Short id of its own kind of "connection" resources; none (D445): the interface has no
    /// anchor resource and `interfaces.call` needs none.
    pub kind: Option<String>,
    /// D487 §13 (K-f): more of its own kinds whose resources reach it through `interfaces.call(…, { resource })`.
    pub kinds: Vec<String>,
}

impl Implements {
    /// Whether resources of its own kind `short` reach it.
    pub fn anchors(&self, short: &str) -> bool {
        self.kind.as_deref() == Some(short) || self.kinds.iter().any(|k| k == short)
    }
}

/// Round 18 (X5): `contributes.resultActions[]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResultActionDecl {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub icon: Option<String>,
    pub output_types: Vec<OutputType>,
    pub action: String,
}

/// Round 19 (D448): `contributes.actions[].ai` — the action may be run by an AI client.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionAi {
    /// Must be `true`: the plugin answers for the action being read-only.
    pub read_only: bool,
    /// Text key: what the action does, for the AI.
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub params: Vec<AiParam>,
    /// Another action of this plugin that names the parameters of a resource (`describe`).
    #[serde(default)]
    pub describe: Option<String>,
}

/// One parameter an AI may pass (§2.3 of round19-protocol).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiParam {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub options: Option<Vec<String>>,
    #[serde(default)]
    pub default: Option<String>,
}

/// Round 19 (D448): `contributes.aiTools[]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiToolDecl {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
    pub action: String,
    #[serde(default)]
    pub free_query: bool,
}

/// One interface language a plugin provides (round 11, D379).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageDecl {
    pub locale: String,
    /// The language's own name for itself.
    pub name: String,
    /// The shell texts file, relative to the package.
    pub shell: String,
}

/// Round 11: limits of `contributes.languages`.
pub const MAX_LOCALE_LEN: usize = 35;
pub const MAX_LANGUAGE_NAME: usize = 100;
pub const MAX_LANGUAGES: usize = 64;
pub const MAX_LANGUAGE_FILE: u64 = 1024 * 1024;

/// One dependency (round 7): another plugin's id and a semver range of its active version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Depend {
    pub id: String,
    pub range: String,
    pub req: semver::VersionReq,
}

/// One exported kind (round 7, D342): what plugins depending on this one may do with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportKind {
    /// Short name of one of this plugin's kinds.
    pub id: String,
    /// Dependents may add actions to it.
    pub actions: bool,
    /// Dependents may read its resources.
    pub read: bool,
}

/// Most dependencies one manifest may list.
pub const MAX_DEPENDS: usize = 32;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Requires {
    #[serde(default)]
    pub files: bool,
    /// D307: hosts written here, and/or hosts taken from this plugin's own resources.
    #[serde(default)]
    pub network: Option<NetworkReq>,
    /// D305/D306: secret names it may use; `plaintext` lets it read values (a separate permission).
    #[serde(default)]
    pub secrets: Option<SecretsReq>,
    /// Round 6 (D331): external programs `host.process` may run, by name.
    #[serde(default)]
    pub programs: Vec<ProgramDecl>,
    #[serde(default)]
    pub resources: bool,
    /// D487 §13 (K-b): `host.resources.embed` — what other resources show where they are embedded.
    #[serde(default)]
    pub contents: bool,
    /// D487 §25 (K14): `host.runs.call` — run other resources (as the user would, from their pages).
    #[serde(default)]
    pub runs: bool,
    /// D487 §37 (K21): `host.code.run` — run a set of files in an empty sandbox (pure computation).
    #[serde(default)]
    pub code: bool,
    /// Round 7 (D342): `{ "install": true }` — may ask the user to install other plugins.
    /// Checked by hand (`badPlugins`).
    #[serde(default)]
    pub plugins: Option<serde_json::Value>,
    /// Stage 3: resource packages beyond the plugin's own kinds and release lists (each a permission of its own).
    #[serde(default)]
    pub packages: Option<PackagesReq>,
    /// Stage 6 §8.3 (D574): `host.letters.file` — put what it fetched into the user's register of letters received
    /// (`true`, or `{ "file": true }`). Stage 6.5 §7.5 (D696): `{ "receive": true }` — hand a signed letter to anyone it
    /// fetched (a call from a release place) to the kernel to take (`host.letters.receive`).
    #[serde(default)]
    pub letters: LettersReq,
    /// Stage 6 §12.4 (D583): `host.resources.snapshot` — read the raw rows of the one subtree the user chose on the
    /// plugin's page (a reference field of the resource being run), in a run.
    #[serde(default)]
    pub snapshot: bool,
    /// 7-0 §7.8 (D621): `host.evidence.*` — list the originals kept, make volumes of proofs over them, have this device
    /// witness a volume (only where the user acted or at the plugin's own alarm), export one item's proof.
    #[serde(default)]
    pub evidence: bool,
}

/// Stage 3: `requires.packages`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackagesReq {
    /// `host.packages.requestImport`: may ask the user to import a package (they confirm it as when they import one).
    #[serde(default)]
    pub import: bool,
    /// `host.packages.publish/reprint` of any resource, not only of its own kinds — only where the user acted.
    #[serde(default)]
    pub publish_any: bool,
    /// `host.listing.write`: may have the user's identity sign a release list of a folder, where the user acted.
    #[serde(default)]
    pub listing: bool,
}

impl Requires {
    /// Stage 3: `requires.packages.import`.
    pub fn packages_import(&self) -> bool {
        self.packages.as_ref().is_some_and(|p| p.import)
    }
    /// Stage 3: `requires.packages.publishAny`.
    pub fn packages_publish_any(&self) -> bool {
        self.packages.as_ref().is_some_and(|p| p.publish_any)
    }
    /// Stage 3: `requires.packages.listing`.
    pub fn packages_listing(&self) -> bool {
        self.packages.as_ref().is_some_and(|p| p.listing)
    }
    /// `requires.plugins.install: true`.
    pub fn plugins_install(&self) -> bool {
        self.plugins.as_ref().and_then(|v| v.get("install")).and_then(serde_json::Value::as_bool) == Some(true)
    }
}

/// One declared external program (D331): `system` (found in the fixed system folders) or
/// `plugin` (its own: `plugin-data/<id>/bin/<name>`, then `path` inside the package).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProgramDecl {
    pub name: String,
    pub source: String,
    #[serde(default)]
    pub path: Option<String>,
    /// Round 15 (X1): for a system program, more folders to look in when the fixed ones do not
    /// have it, in order: absolute, no `..`, at most one `*`, inside one component (`*` or
    /// `tool@*`: the folders there whose names match; tried in descending name order, so
    /// `/Library/X/*/bin` finds the highest version first).
    #[serde(default)]
    pub search_paths: Option<Vec<String>>,
}

/// Round 15: at most this many `searchPaths` per program.
pub const MAX_SEARCH_PATHS: usize = 8;

/// Whether a `searchPaths` entry is acceptable.
pub fn valid_search_path(p: &str) -> bool {
    let parts: Vec<&str> = p.split('/').collect();
    // Round 17: `~/…` is the current user's home folder.
    (p.starts_with('/') || p.starts_with("~/"))
        && p.len() <= 512
        && !parts.iter().any(|c| *c == ".." || *c == ".")
        // Review #5: at most one `*` in all, inside one component (`tool@*`).
        && p.matches('*').count() <= 1
}

pub const PROGRAM_SYSTEM: &str = "system";
pub const PROGRAM_PLUGIN: &str = "plugin";

/// Round 6 (D335): the events a plugin can subscribe to.
pub const EVENTS: &[&str] = &["resource.changed", "run.ended", "letter.received", "letter.replied", "letter.reply", "letter.ballot"];

/// Round 16 (X13): what the manifest's `activation` may name; each is also an event its handler
/// registers for with `host.events.on`.
pub const ACTIVATIONS: &[&str] = &["workspace.opened"];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NetworkReq {
    /// `host`, `host:port`, or `*.domain` (any subdomain).
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Hosts of fields declared `"grants": "network"` in its own resources (I.10h).
    #[serde(default)]
    pub from_resources: bool,
    /// 7-0 §8.3 (D630): the registry this computer uses (the host's setting; see `host.network.registry()`).
    #[serde(default)]
    pub registry: bool,
    /// Stage 4.5 §10.1 (D562): where tokens taken with `captureSession` may be kept — `memory` (the default: gone when
    /// the worker stops, signed out at the other side first) or `keychain` (the person's key file / keychain). A
    /// request can only choose stricter.
    #[serde(default)]
    pub session_storage: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecretsReq {
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub plaintext: bool,
}

/// A body field of a kind with a meaning the kernel acts on (round 4).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldDecl {
    #[serde(rename = "type")]
    pub ty: DeclType,
    /// `network`: the host of this field's URL is granted to the plugin (D307).
    #[serde(default)]
    pub grants: Option<String>,
    /// D318: text that may contain `{{secret:name}}`; names in the *saved* text are the secrets the
    /// user lets the plugin use for this resource.
    #[serde(default)]
    pub secrets: bool,
    /// Round 5 (D321): a text field whose `[[name]]` marks are references to other resources.
    #[serde(default)]
    pub refs: bool,
    /// Round 6: a label key (or text) for the field, shown e.g. in the reference panel.
    #[serde(default)]
    pub label: Option<String>,
    /// D484 §16: for an `attachment` field, what it takes (only `image` so far).
    #[serde(default)]
    pub accept: Vec<String>,
    /// D487 §21 (K10): a withheld field — a published copy's `student` variant carries it only when revealed (or as
    /// fingerprints, when the kind's `seal` gives some).
    #[serde(default)]
    pub withheld: bool,
    /// 7-0 §8.4 (D632): `false` — only the person changes it, by hand: an AI's proposal may not (a switch that lets
    /// this computer sign for others).
    #[serde(default = "yes")]
    pub ai_writable: bool,
}

/// Type of a declared body field: the view field kinds plus `ref` (a single reference stored as
/// `{ "ref": "<id>" }`, round 5). Manifest-only; the protocol's `FieldKind` is unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeclType {
    Text,
    Longtext,
    Code,
    Number,
    Boolean,
    Date,
    Datetime,
    Enum,
    Secret,
    Ref,
    /// D484 §16: a file kept by its content, `{ "blob": … }`.
    Attachment,
    /// D629: a list of rows (`[{…}]`); with `grants: "network"`, each row's `url` is granted.
    Rows,
}

impl FieldDecl {
    /// A text field holding `[[name]]` references.
    pub fn text_refs(&self) -> bool {
        self.refs && matches!(self.ty, DeclType::Text | DeclType::Longtext | DeclType::Code)
    }

    pub fn holds_secret_refs(&self) -> bool {
        self.secrets
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Contributes {
    #[serde(default)]
    pub kinds: Vec<KindDecl>,
    #[serde(default)]
    pub pages: Vec<PageDecl>,
    #[serde(default)]
    pub trees: Vec<TreeDecl>,
    #[serde(default)]
    pub commands: Vec<CommandDecl>,
    #[serde(default)]
    pub menus: Menus,
    #[serde(default)]
    pub locales: BTreeMap<String, String>,
    /// D284: things a page or the palette can run.
    #[serde(default)]
    pub actions: Vec<ActionDef>,
    #[serde(default)]
    pub settings: Vec<SettingDecl>,
    /// Round 6 (D335): events it subscribes to (`host.events.on` only for these).
    #[serde(default)]
    pub events: Vec<String>,
    /// Round 11 (D379): `[{ "locale", "name", "shell" }]`, checked by hand (`badLanguages`).
    #[serde(default, rename = "languages")]
    pub languages_raw: Option<serde_json::Value>,
    /// Round 18 (X5): buttons for the result area of a finished run.
    #[serde(default)]
    pub result_actions: Vec<ResultActionDecl>,
    /// Round 19 (D448): read-only tools for AI clients.
    #[serde(default)]
    pub ai_tools: Vec<AiToolDecl>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputType {
    Table,
    Text,
    Link,
    /// D567: a file (`RunOutput::File`), given as `output.file`.
    File,
    None,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionDef {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub icon: Option<String>,
    /// Kinds (short names) this action applies to; absent = not bound to a resource.
    #[serde(default)]
    pub kinds: Option<Vec<String>>,
    pub output: OutputType,
    #[serde(default)]
    pub shortcut: Option<Vec<String>>,
    #[serde(default)]
    pub save_first: bool,
    /// A text key the shell shows before running (D289).
    #[serde(default)]
    pub confirm: Option<String>,
    /// Round 19 (D448): an AI client may run it (read-only).
    #[serde(default)]
    pub ai: Option<ActionAi>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingType {
    Text,
    Number,
    Boolean,
    Enum,
    /// Round 18: the id of a resource of one of `kinds` (`""` = none).
    Resource,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingDecl {
    pub name: String,
    pub label: String,
    #[serde(rename = "type")]
    pub ty: SettingType,
    pub default: String,
    #[serde(default)]
    pub options: Option<Vec<SettingOption>>,
    /// Round 18: for `resource`: the kinds it may name (own short names, full `<plugin>:<kind>`,
    /// or `@implements:<interface>` of an interface the plugin `uses`).
    #[serde(default)]
    pub kinds: Option<Vec<String>>,
    #[serde(default)]
    pub hint: Option<String>,
}

impl SettingDecl {
    /// Whether `v` is a valid value of this setting (text form).
    pub fn accepts(&self, v: &str) -> bool {
        match self.ty {
            SettingType::Text => true,
            SettingType::Number => v.trim().parse::<f64>().is_ok_and(f64::is_finite),
            SettingType::Boolean => v == "true" || v == "false",
            SettingType::Enum => self.options.as_ref().is_some_and(|o| o.iter().any(|x| x.value == v)),
            // Whether the resource exists and is of the right kind is for the kernel to check.
            SettingType::Resource => v.len() <= 128,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResultTabM {
    pub id: String,
    #[serde(rename = "type")]
    pub tab_type: onedesk_protocol::ResultTabType,
    pub label: String,
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KindDecl {
    pub id: String,
    pub label: String,
    pub icon: String,
    #[serde(default)]
    pub tree: Option<String>,
    #[serde(default)]
    pub page: Option<String>,
    #[serde(default)]
    pub new_name: Option<String>,
    #[serde(default)]
    pub defaults: JsonMap,
    #[serde(default)]
    pub draggable: bool,
    #[serde(default)]
    pub accepts: Vec<String>,
    #[serde(default)]
    pub menu: Vec<String>,
    /// Body keys with a kernel meaning: secret fields, granting fields.
    #[serde(default)]
    pub fields: BTreeMap<String, FieldDecl>,
    /// D375: the code supplies children (`kinds.handle(kind, { children })`) after the stored ones.
    #[serde(default)]
    pub children: bool,
    /// Round 12 (D390): drops onto its nodes go to the code (`kinds.handle(kind, { drop })`).
    #[serde(default)]
    pub drop: bool,
    /// D481: what a resource of the kind shows where another embeds it comes from the code
    /// (`kinds.handle(kind, { embed })`).
    #[serde(default)]
    pub embed: bool,
    /// D487 §13 (K-c): where a node lands when it is moved into (or made in) a resource of the kind is decided
    /// by the code (`kinds.handle(kind, { place })`).
    #[serde(default)]
    pub place: bool,
    /// D487 §35 (K19): resources of this kind take letters (a received letter is put under one). 7-0 §8.4 (D632): `"own"` —
    /// only letters whose root is of this plugin's kinds (a witness request goes to the register that answers it, never
    /// into the general inbox, and the inbox does not lose its place).
    #[serde(default)]
    pub letters: LetterPlace,
    /// Stage 6 §8.3 (D574): what `host.letters.file` makes of this kind in a register of this plugin's: `letter` (the
    /// filing itself, the reader's own) or `page` (each thing filed, a read-only copy). At most one of each.
    #[serde(default)]
    pub filed: Option<String>,
    /// Stage 4 §8.1 (同-5): a resource of this kind is the root of a sync unit (a book and what is in it).
    #[serde(default)]
    pub unit: bool,
    /// Stage 5 §15 (书-21): a reader's own layer — bookmarks, notes — that may be made inside a read-only copy (the
    /// copy's guard lets it in; an import of a new edition leaves it). The kernel knows no bookmark.
    #[serde(default, rename = "readerLayer")]
    pub reader_layer: bool,
    /// Stage 6 §10.2 (补-28, D578): a resource of this kind may set its own alarm (`host.wake.set`); when it rings the
    /// kernel runs its action `wake`. A permission (`wakes:<kind>`).
    #[serde(default)]
    pub wakes: bool,
    /// Stage 7 §6.4 (D721): the things a page of this kind does that may be granted apart (`act:<name>` in a members
    /// table): each a page event, a run action, or the filling in (a save) when it names neither.
    #[serde(default)]
    pub acts: Vec<ActDecl>,
    /// Stage 7 §6.4 (D721, 共-28): pages of this kind are put in an order in one place; a book with them shared by
    /// more than one person needs a host keeping its master copy.
    #[serde(default)]
    pub order: bool,
}

/// One of a kind's `acts` (stage 7 §6.4).
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActDecl {
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
}

/// Most acts a kind declares.
pub const MAX_ACTS: usize = 32;

/// Which letters a kind takes (`letters`: `false`, `true`, or `"own"`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LetterPlace {
    #[default]
    None,
    /// Any letter (the general inbox).
    Any,
    /// Only letters whose root is of this plugin's kinds.
    Own,
}

impl<'de> Deserialize<'de> for LetterPlace {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::Bool(false) => Ok(LetterPlace::None),
            serde_json::Value::Bool(true) => Ok(LetterPlace::Any),
            serde_json::Value::String(s) if s == "own" => Ok(LetterPlace::Own),
            other => Err(serde::de::Error::custom(format!("letters: expected true, false or \"own\", got {other}"))),
        }
    }
}

impl KindDecl {
    /// D311: body keys a plugin may not write — fields granting network access and secret fields.
    pub fn protected_fields(&self) -> Vec<String> {
        self.fields
            .iter()
            .filter(|(_, f)| f.grants.is_some() || f.secrets || f.ty == DeclType::Secret)
            .map(|(n, _)| n.clone())
            .collect()
    }
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageDecl {
    pub id: String,
    #[serde(default)]
    pub actions: Vec<ActionDeclM>,
    #[serde(default)]
    pub result_tabs: Vec<ResultTabM>,
    /// Re-render with the draft ~300 ms after bound content stops changing (§9.3).
    #[serde(default)]
    pub recompute: bool,
    /// D466: every tab can pick an environment, so a page uses it unless its manifest says
    /// `"usesEnv": false` (an exception the user agreed to, e.g. the welcome page).
    #[serde(default = "yes")]
    pub uses_env: bool,
    /// Round 11 (D382): a standalone page (no kind or tree uses it) the shell opens when it starts
    /// with no tabs. At most one per plugin.
    #[serde(default)]
    pub startup: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionDeclM {
    pub id: String,
    pub role: ActionRole,
    pub label: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub primary: Option<bool>,
    #[serde(default)]
    pub danger: Option<bool>,
    #[serde(default)]
    pub shortcut: Option<Vec<String>>,
    /// `run` / `save-run`: the action (short id in `contributes.actions`) this item runs.
    #[serde(default)]
    pub action: Option<String>,
    /// Round 17 (D429): instead of `action`, a command (short id in `contributes.commands`).
    #[serde(default)]
    pub command: Option<String>,
    /// Round 17 (D436): the shell checks no required fields before this item.
    #[serde(default)]
    pub ignore_required: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TreeDecl {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub source: TreeSource,
    #[serde(default)]
    pub page: Option<String>,
    #[serde(default)]
    pub toolbar: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommandDecl {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub icon: Option<String>,
    /// D296: listed in the command palette (needs no node). Default false.
    #[serde(default)]
    pub palette: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Menus {
    #[serde(default)]
    pub new: Vec<String>,
}

/// A loaded, validated plugin package.
#[derive(Debug, Clone)]
pub struct Plugin {
    pub id: String,
    pub version: String,
    pub dir: PathBuf,
    /// Fingerprint of `manifest.json` (a re-installed version with other content is reloaded).
    pub manifest_hash: String,
    pub manifest: Manifest,
    /// Locale → (key → text).
    pub locales: BTreeMap<String, BTreeMap<String, String>>,
    /// Stage 1 (D-5): the package's signature as checked (by the main process for `.index`, else here).
    pub signing: onedesk_formats::Signing,
}

/// Round 12 (D389): the permission id of `requires.resources: true`.
pub const PERM_RESOURCES_ALL: &str = "resourcesAll";
/// D487 §13 (K-b): the permission id of `requires.contents: true`.
pub const PERM_CONTENTS: &str = "contents";

/// D487 §25 (K14): the permission id of `requires.runs: true`.
pub const PERM_RUNS: &str = "runs";
/// D487 §37 (K21): the permission id of `requires.code: true`.
pub const PERM_CODE: &str = "code";
/// Stage 6 §8.3 (D574): the permission id of `requires.letters: true`.
pub const PERM_LETTERS: &str = "letters";
/// Stage 6.5 (D696): the permission id of `requires.letters: { receive: true }`.
pub const PERM_LETTERS_RECEIVE: &str = "letters.receive";

/// `requires.letters`: `true` (as stage 6: filing) or `{ file?, receive? }`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LettersReq {
    pub file: bool,
    pub receive: bool,
}

impl<'de> Deserialize<'de> for LettersReq {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Obj {
            #[serde(default)]
            file: bool,
            #[serde(default)]
            receive: bool,
        }
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Either {
            B(bool),
            O(Obj),
        }
        Ok(match Either::deserialize(d).map_err(|_| serde::de::Error::custom("letters: expected true, false or { file, receive }"))? {
            Either::B(b) => LettersReq { file: b, receive: false },
            Either::O(o) => LettersReq { file: o.file, receive: o.receive },
        })
    }
}
/// Stage 6 §12.4 (D583): the permission id of `requires.snapshot: true`.
pub const PERM_SNAPSHOT: &str = "snapshot";
/// 7-0 §7.8 (D621): the permission id of `requires.evidence: true`.
pub const PERM_EVIDENCE: &str = "evidence";

/// Stage 3: the permission ids of `requires.packages`.
pub const PERM_PACKAGES_IMPORT: &str = "packages.import";
pub const PERM_PACKAGES_PUBLISH_ANY: &str = "packages.publishAny";
pub const PERM_PACKAGES_LISTING: &str = "packages.listing";

/// One permission atom; a version's permission set is a set of these (D299).
pub fn permission_atoms(m: &Manifest) -> BTreeSet<String> {
    let mut a = BTreeSet::new();
    let r = &m.requires;
    if r.files {
        a.insert("files".to_string());
    }
    if let Some(n) = &r.network {
        for h in &n.hosts {
            a.insert(format!("network:{}", h.to_ascii_lowercase()));
        }
        if n.from_resources {
            a.insert("network:@resources".to_string());
        }
    }
    if let Some(sec) = &r.secrets {
        for n in &sec.names {
            a.insert(format!("secrets:{n}"));
        }
        if sec.plaintext {
            a.insert("secrets.plaintext".to_string());
        }
    }
    // D331: the program list is part of the fingerprint; the plugin's own are marked. Stage 1 (D-6): so is every
    // folder a system program is also looked for in (`programs:<name> in <folder>`): a new folder is a new permission.
    for p in &r.programs {
        if p.source == PROGRAM_PLUGIN {
            a.insert(format!("programs:{} (plugin)", p.name));
        } else {
            a.insert(format!("programs:{}", p.name));
            for dir in p.search_paths.iter().flatten() {
                a.insert(format!("programs:{} in {dir}", p.name));
            }
        }
    }
    // D389: the basic information of every resource (`resources.search`); no detail.
    if r.resources {
        a.insert(PERM_RESOURCES_ALL.to_string());
    }
    // D487 §13 (K-b): reading what other resources show (their embed views); no detail.
    if r.contents {
        a.insert(PERM_CONTENTS.to_string());
    }
    if r.runs {
        a.insert(PERM_RUNS.to_string());
    }
    if r.code {
        a.insert(PERM_CODE.to_string());
    }
    if r.letters.file {
        a.insert(PERM_LETTERS.to_string());
    }
    if r.letters.receive {
        a.insert(PERM_LETTERS_RECEIVE.to_string());
    }
    if r.snapshot {
        a.insert(PERM_SNAPSHOT.to_string());
    }
    if r.evidence {
        a.insert(PERM_EVIDENCE.to_string());
    }
    // Stage 6 §10.2 (补-28, D578): the kinds that may wake on time and run (said when the plugin is installed).
    for k in m.contributes.kinds.iter().filter(|k| k.wakes) {
        a.insert(format!("wakes:{}:{}", m.id, k.id));
    }
    if r.plugins_install() {
        a.insert("plugins".to_string());
    }
    // Stage 3: asking to import, publishing anything, signing release lists.
    if r.packages_import() {
        a.insert(PERM_PACKAGES_IMPORT.to_string());
    }
    if r.packages_publish_any() {
        a.insert(PERM_PACKAGES_PUBLISH_ANY.to_string());
    }
    if r.packages_listing() {
        a.insert(PERM_PACKAGES_LISTING.to_string());
    }
    // Review #5 (D444): using an interface lets it read the implementers' connections and call them.
    for u in &m.uses {
        a.insert(format!("uses:{u}"));
    }
    // D347: kinds of other plugins it reads through their exports are a permission.
    for k in foreign_kinds(m) {
        a.insert(format!("resources:{k}"));
    }
    // D357: kinds shown with another plugin's page let that plugin's code read them.
    for k in &m.contributes.kinds {
        if let Some(pg) = k.page.as_deref().filter(|pg| is_foreign(m, pg)) {
            a.insert(format!("pages:{pg}"));
        }
    }
    a
}

/// A `tree` / `page` written as another plugin's full name `<plugin>:<name>` (round 8).
pub fn is_foreign(m: &Manifest, name: &str) -> bool {
    Registry::split(name).is_some_and(|(pid, _)| pid != m.id)
}

/// Full names of other plugins' trees and pages a kind is declared with (round 8, D356–D357).
pub fn foreign_refs(m: &Manifest, k: &KindDecl) -> Vec<String> {
    [k.tree.as_deref(), k.page.as_deref()].into_iter().flatten().filter(|n| is_foreign(m, n)).map(String::from).collect()
}

/// Full names (`<plugin>:<kind>`) of other plugins' kinds this manifest's actions name (round 7):
/// the kinds it may add actions to and read, when the other plugin exports them.
pub fn foreign_kinds(m: &Manifest) -> BTreeSet<String> {
    m.contributes
        .actions
        .iter()
        .flat_map(|a| a.kinds.iter().flatten())
        .filter(|k| k.contains(':') && Registry::split(k).is_some_and(|(pid, _)| pid != m.id))
        .cloned()
        .collect()
}

/// The permission id an atom belongs to (`network:x` → `network`).
pub fn atom_id(atom: &str) -> &str {
    atom.split(':').next().unwrap_or(atom)
}

/// The permission fingerprint shown and confirmed (D312): a hash of the atom list (SHA-256, D359).
pub fn perm_fingerprint(atoms: &BTreeSet<String>) -> String {
    crate::util::sha256_hex(atoms_fingerprint(atoms).as_bytes())
}

/// Atom list stored when a version's permissions are confirmed.
pub fn atoms_fingerprint(atoms: &BTreeSet<String>) -> String {
    atoms.iter().cloned().collect::<Vec<_>>().join("\n")
}

impl Plugin {
    pub fn permissions(&self) -> BTreeSet<String> {
        permission_atoms(&self.manifest)
    }

    /// Stage 1 (D-6): it runs programs on this computer, outside the sandbox.
    pub fn runs_programs(&self) -> bool {
        !self.manifest.requires.programs.is_empty()
    }

    /// Stage 1 (D-6): the programs it runs, each `name` or `name → folder, folder…` (where else it looks for it).
    pub fn program_list(&self) -> Vec<String> {
        self.manifest
            .requires
            .programs
            .iter()
            .map(|p| match p.search_paths.as_deref().filter(|s| !s.is_empty()) {
                Some(paths) => format!("{} → {}", p.name, paths.join(", ")),
                None => p.name.clone(),
            })
            .collect()
    }

    /// Display form (`PluginPermission`): one entry per id, details joined.
    pub fn permission_list(&self, granted: impl Fn(&str) -> bool) -> Vec<onedesk_protocol::PluginPermission> {
        let mut by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for a in self.permissions() {
            let id = atom_id(&a).to_string();
            let detail = a.split_once(':').map(|(_, d)| d.to_string());
            let e = by_id.entry(id).or_default();
            if let Some(d) = detail {
                e.push(d);
            }
        }
        by_id
            .into_iter()
            .map(|(id, details)| onedesk_protocol::PluginPermission {
                granted: granted(&id),
                required: true,
                detail: details.join(", "),
                id,
            })
            .collect()
    }

    pub fn semver(&self) -> semver::Version {
        semver::Version::parse(&self.version).unwrap_or(semver::Version::new(0, 0, 0))
    }

    /// Whether this version can take over data bound to `from` (§7.6).
    pub fn upgrades_from(&self, from: &str) -> bool {
        let (Some(req), Ok(v)) = (self.manifest.upgrades_from.as_deref(), semver::Version::parse(from)) else { return false };
        semver::VersionReq::parse(req).is_ok_and(|r| r.matches(&v)) && v < self.semver()
    }

    pub fn actor(&self) -> crate::pipeline::Actor {
        crate::pipeline::Actor::Plugin { id: self.id.clone(), version: self.version.clone() }
    }

    /// The multi-language form of a manifest text key; the key itself when no locale has it.
    pub fn label(&self, key: &str) -> Label {
        let m: BTreeMap<String, String> =
            self.locales.iter().filter_map(|(loc, t)| t.get(key).map(|v| (loc.clone(), v.clone()))).collect();
        if m.is_empty() {
            Label::Text(key.to_string())
        } else {
            Label::Localized(m)
        }
    }

    /// The text of `key` in `locale`, falling back to `en-US`, then the key.
    pub fn text(&self, key: &str, locale: Option<&str>) -> String {
        locale
            .and_then(|l| self.locales.get(l))
            .and_then(|t| t.get(key))
            .or_else(|| self.locales.get("en-US").and_then(|t| t.get(key)))
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }

    /// Every text key in the package, as `Label`s (handed to the sandbox for `ctx.t`).
    pub fn all_labels(&self) -> BTreeMap<String, Label> {
        let keys: HashSet<&String> = self.locales.values().flat_map(|t| t.keys()).collect();
        keys.into_iter().map(|k| (k.clone(), self.label(k))).collect()
    }

    pub fn full(&self, short: &str) -> String {
        format!("{}:{short}", self.id)
    }

    pub fn kind(&self, short: &str) -> Option<&KindDecl> {
        self.manifest.contributes.kinds.iter().find(|k| k.id == short)
    }
    /// The plugin and short name of the page a kind's `page` names (round 8: another plugin's,
    /// by full name; else its own).
    pub fn page_ref(&self, name: &str) -> (String, String) {
        match Registry::split(name) {
            Some((pid, short)) => (pid.to_string(), short.to_string()),
            None => (self.id.clone(), name.to_string()),
        }
    }

    pub fn page(&self, short: &str) -> Option<&PageDecl> {
        self.manifest.contributes.pages.iter().find(|p| p.id == short)
    }
    pub fn tree(&self, short: &str) -> Option<&TreeDecl> {
        self.manifest.contributes.trees.iter().find(|t| t.id == short)
    }
    pub fn command(&self, short: &str) -> Option<&CommandDecl> {
        self.manifest.contributes.commands.iter().find(|c| c.id == short)
    }
    pub fn action(&self, short: &str) -> Option<&ActionDef> {
        self.manifest.contributes.actions.iter().find(|a| a.id == short)
    }
    pub fn program(&self, name: &str) -> Option<&ProgramDecl> {
        self.manifest.requires.programs.iter().find(|p| p.name == name)
    }
    pub fn setting(&self, name: &str) -> Option<&SettingDecl> {
        self.manifest.contributes.settings.iter().find(|x| x.name == name)
    }

    /// A tree reference from the manifest: kernel trees by full name, own trees by short name.
    pub fn tree_ref(&self, name: &str) -> String {
        // Round 8: another plugin's exported tree, by its full name.
        if KERNEL_TREES.contains(&name) || name.contains(':') {
            name.to_string()
        } else {
            self.full(name)
        }
    }

    /// A kind reference (`accepts`): `*`, a full name, or one of this plugin's short names.
    pub fn kind_ref(&self, name: &str) -> String {
        if name == "*" || name.contains(':') {
            name.to_string()
        } else {
            self.full(name)
        }
    }

    /// A command reference: kernel commands by full name, own commands by short name.
    pub fn command_ref(&self, name: &str) -> String {
        if KERNEL_COMMANDS.contains(&name) {
            name.to_string()
        } else {
            self.full(name)
        }
    }
}

/// Why a package was not loaded. `reason` is a stable code, not a sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub path: PathBuf,
    pub reason: String,
    pub detail: String,
}

fn reject(path: &Path, reason: &str, detail: impl Into<String>) -> Rejection {
    Rejection { path: path.to_path_buf(), reason: reason.into(), detail: detail.into() }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' || c == '_')
        && !id.starts_with('.')
        && !id.ends_with('.')
        && id != "core"
}

/// `host`, `host:port`, `*.domain`, an IPv4 address; lower case letters, digits, `-`, `.`.
pub fn valid_host_pattern(h: &str) -> bool {
    let (host, port) = match h.rsplit_once(':') {
        Some((a, p)) => (a, Some(p)),
        None => (h, None),
    };
    if port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return false;
    }
    let host = host.strip_prefix("*.").unwrap_or(host);
    !host.is_empty()
        && host.len() <= 253
        && host.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        && !host.starts_with('.')
        && !host.ends_with('.')
}

/// Secret names: letters, digits, `.`, `-`, `_`; at most 128.
pub fn valid_secret_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 128 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
}

fn valid_short(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// D331: `[A-Za-z0-9._-]{1,64}`.
pub fn valid_program_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n != "." && n != ".." && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A plugin program's path in the package: relative, no `..`; when the file exists, it (after
/// following links) must stay inside the package. A missing file is allowed (reported at run time).
pub fn package_program(dir: &Path, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    if rel.is_empty() || p.is_absolute() || p.components().any(|c| !matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
        return None;
    }
    let full = dir.join(p);
    if full.symlink_metadata().is_ok() {
        let real = full.canonicalize().ok()?;
        let root = dir.canonicalize().ok()?;
        if !real.starts_with(&root) {
            return None;
        }
    }
    Some(full)
}

/// A relative path inside the package (no `..`, not absolute).
fn inside(dir: &Path, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute() || p.components().any(|c| !matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
        return None;
    }
    let full = dir.join(p);
    full.is_file().then_some(full)
}

/// Loads and validates the package in `dir` (= `<plugins>/<id>/<version>`).
pub fn load_package(dir: &Path) -> Result<Plugin, Rejection> {
    load_package_opts(dir, true)
}

/// `check_folder = false` for a package the user picked to install (any folder name).
pub fn load_package_opts(dir: &Path, check_folder: bool) -> Result<Plugin, Rejection> {
    let mpath = dir.join("manifest.json");
    let bytes = std::fs::read(&mpath).map_err(|e| reject(dir, "noManifest", e.to_string()))?;
    let mut p = parse_package(dir, &bytes, check_folder)?;
    // Stage 1 (D-5): its signature, from every file of the folder.
    p.signing = crate::publishers::signing_of_folder(dir);
    Ok(p)
}

/// Validates a package from its manifest's text (read from the folder, or from `plugins/.index`).
/// Language files are still read from the package.
pub fn parse_package(dir: &Path, bytes: &[u8], check_folder: bool) -> Result<Plugin, Rejection> {
    let folder_version = dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let folder_id = dir.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| reject(dir, "badJson", e.to_string()))?;
    let m: Manifest = serde_json::from_value(raw).map_err(|e| reject(dir, "schema", e.to_string()))?;
    let manifest_hash = crate::util::sha256_hex(bytes);

    if m.api_version != "2" {
        return Err(reject(dir, "apiVersion", m.api_version.clone()));
    }
    if !valid_id(&m.id) {
        return Err(reject(dir, "badId", m.id.clone()));
    }
    if check_folder && m.id != folder_id {
        return Err(reject(dir, "idMismatch", format!("{} in folder {folder_id}", m.id)));
    }
    if semver::Version::parse(&m.version).is_err() {
        return Err(reject(dir, "badVersion", m.version.clone()));
    }
    if check_folder && m.version != folder_version {
        return Err(reject(dir, "versionMismatch", format!("{} in folder {folder_version}", m.version)));
    }
    if inside(dir, &m.main).is_none() || !m.main.ends_with(".js") {
        return Err(reject(dir, "mainMissing", m.main.clone()));
    }

    let c = &m.contributes;
    let mut seen = HashSet::new();
    for (group, ids) in [
        ("kind", c.kinds.iter().map(|k| k.id.as_str()).collect::<Vec<_>>()),
        ("page", c.pages.iter().map(|p| p.id.as_str()).collect()),
        ("tree", c.trees.iter().map(|t| t.id.as_str()).collect()),
        ("command", c.commands.iter().map(|x| x.id.as_str()).collect()),
        ("action", c.actions.iter().map(|x| x.id.as_str()).collect()),
        ("setting", c.settings.iter().map(|x| x.name.as_str()).collect()),
    ] {
        for id in ids {
            if !valid_short(id) {
                return Err(reject(dir, "badName", format!("{group} {id}")));
            }
            if !seen.insert((group, id)) {
                return Err(reject(dir, "duplicate", format!("{group} {id}")));
            }
        }
    }
    let has_page = |p: &str| c.pages.iter().any(|x| x.id == p);
    let has_cmd = |x: &str| KERNEL_COMMANDS.contains(&x) || c.commands.iter().any(|y| y.id == x);
    let deps = parse_depends(dir, &m)?;
    // Round 8 (D356–D357): `tree` / `page` may name another plugin's by full name; that plugin
    // must be in `depends` (whether it exports them is judged when used, against its active version).
    let foreign_ok = |what: &str, k: &KindDecl, name: &str| -> Result<(), Rejection> {
        let (pid, short) = Registry::split(name).ok_or_else(|| reject(dir, "badName", format!("kind {} {what} {name}", k.id)))?;
        if !valid_id(pid) || !valid_short(short) {
            return Err(reject(dir, "badName", format!("kind {} {what} {name}", k.id)));
        }
        if !deps.iter().any(|d| d.id == pid) {
            return Err(reject(dir, "undeclaredDepend", format!("kind {} {what} {name}", k.id)));
        }
        Ok(())
    };
    for k in &c.kinds {
        if let Some(p) = &k.page {
            if p.contains(':') {
                foreign_ok("page", k, p)?;
            } else if !has_page(p) {
                return Err(reject(dir, "unknownPage", format!("kind {} page {p}", k.id)));
            }
        }
        if let Some(t) = &k.tree {
            if t.contains(':') {
                foreign_ok("tree", k, t)?;
                // A kind in another plugin's tree accepts only kinds of its own plugin.
                if let Some(a) = k.accepts.iter().find(|a| *a == "*" || (a.contains(':') && !a.starts_with(&format!("{}:", m.id)))) {
                    return Err(reject(dir, "unknownKind", format!("kind {} accepts {a}", k.id)));
                }
            } else {
                let own_stored = c.trees.iter().any(|x| &x.id == t && x.source == TreeSource::Stored);
                if !KERNEL_TREES.contains(&t.as_str()) && !own_stored {
                    return Err(reject(dir, "unknownTree", format!("kind {} tree {t}", k.id)));
                }
            }
        }
        // Supplied children are shown under the kind's node, so it needs a tree.
        if k.children && k.tree.is_none() {
            return Err(reject(dir, "childrenWithoutTree", format!("kind {}", k.id)));
        }
        // Round 12: drops arrive on the kind's nodes, so it needs a tree as well.
        if k.drop && k.tree.is_none() {
            return Err(reject(dir, "dropWithoutTree", format!("kind {}", k.id)));
        }
        // D487 §13: so does `place`.
        if k.place && k.tree.is_none() {
            return Err(reject(dir, "placeWithoutTree", format!("kind {}", k.id)));
        }
        // Stage 4 §8.1: a unit holds other resources.
        if k.unit && k.accepts.is_empty() {
            return Err(reject(dir, "unitWithoutChildren", format!("kind {}", k.id)));
        }
        // Stage 6 §8.3 (D574): `filed` is `letter` or `page`, each on one kind at most, beside a kind that takes letters.
        if let Some(f) = &k.filed {
            let same = m.contributes.kinds.iter().filter(|o| o.filed.as_deref() == Some(f.as_str())).count();
            if !matches!(f.as_str(), "letter" | "page") || same > 1 || !m.contributes.kinds.iter().any(|o| o.letters == LetterPlace::Any) {
                return Err(reject(dir, "badFiled", format!("kind {}", k.id)));
            }
        }
        // Stage 7 §6.4 (D721): acts are named like ids, once each, by at most an event or an action of the plugin.
        if k.acts.len() > MAX_ACTS {
            return Err(reject(dir, "badAct", format!("kind {}: more than {MAX_ACTS} acts", k.id)));
        }
        for (i, a) in k.acts.iter().enumerate() {
            let name_ok = !a.name.is_empty() && a.name.len() <= 32 && a.name.chars().next().is_some_and(|ch| ch.is_ascii_lowercase()) && a.name.chars().all(|ch| ch.is_ascii_alphanumeric());
            let action_ok = a.action.as_ref().is_none_or(|x| c.actions.iter().any(|y| &y.id == x));
            if !name_ok || a.label.is_empty() || (a.event.is_some() && a.action.is_some()) || !action_ok || k.acts[..i].iter().any(|b| b.name == a.name) {
                return Err(reject(dir, "badAct", format!("kind {} act {}", k.id, a.name)));
            }
        }
        // Stage 6 §10.2 (D578): a kind that wakes has the action an alarm runs, for its own kind.
        if k.wakes && !c.actions.iter().any(|a| a.id == crate::wakes::WAKE_ACTION && a.kinds.as_ref().is_some_and(|ks| ks.iter().any(|x| x == &k.id))) {
            return Err(reject(dir, "wakesWithoutAction", format!("kind {}", k.id)));
        }
        for x in &k.menu {
            if !has_cmd(x) {
                return Err(reject(dir, "unknownCommand", format!("kind {} command {x}", k.id)));
            }
        }
        for a in &k.accepts {
            if a != "*" && !a.contains(':') && !c.kinds.iter().any(|y| &y.id == a) {
                return Err(reject(dir, "unknownKind", format!("kind {} accepts {a}", k.id)));
            }
        }
    }
    let has_kind = |k: &str| c.kinds.iter().any(|y| y.id == k);
    let (exported, exported_trees, exported_pages, exported_actions) = parse_exports(dir, &m)?;
    check_requires_plugins(dir, &m)?;
    check_result_actions(dir, &m)?;
    check_ai(dir, &m)?;
    let (implements, uses) = parse_interfaces(dir, &m, &exported_actions)?;
    for a in &c.actions {
        for k in a.kinds.iter().flatten() {
            // Round 7: `<dependency>:<kind>` names a kind of a plugin this one depends on.
            if let Some((pid, short)) = Registry::split(k) {
                if pid == m.id || !deps.iter().any(|d| d.id == pid) || !valid_short(short) {
                    return Err(reject(dir, "unknownKind", format!("action {} kind {k}", a.id)));
                }
                continue;
            }
            if !has_kind(k) {
                return Err(reject(dir, "unknownKind", format!("action {} kind {k}", a.id)));
            }
        }
    }
    for pg in &c.pages {
        let mut ids = HashSet::new();
        for item in &pg.actions {
            if !ids.insert(item.id.as_str()) {
                return Err(reject(dir, "duplicate", format!("page {} action {}", pg.id, item.id)));
            }
            let runs = matches!(item.role, ActionRole::Run | ActionRole::SaveRun);
            // Round 17 (D429): `action` or `command`, never both.
            if item.action.is_some() && item.command.is_some() {
                return Err(reject(dir, "actionAndCommand", format!("page {} item {}", pg.id, item.id)));
            }
            if let Some(cmd) = &item.command {
                if !runs {
                    return Err(reject(dir, "actionAndCommand", format!("page {} item {}: a command needs role run or save-run", pg.id, item.id)));
                }
                if !c.commands.iter().any(|x| &x.id == cmd) {
                    return Err(reject(dir, "unknownCommand", format!("page {} item {} command {cmd}", pg.id, item.id)));
                }
                continue;
            }
            match (&item.action, runs) {
                (None, true) => return Err(reject(dir, "missingAction", format!("page {} item {}", pg.id, item.id))),
                (Some(a), _) if !c.actions.iter().any(|x| &x.id == a) => {
                    return Err(reject(dir, "unknownAction", format!("page {} item {} action {a}", pg.id, item.id)))
                }
                _ => {}
            }
        }
        let mut tabs = HashSet::new();
        for t in &pg.result_tabs {
            if !valid_short(&t.id) || !tabs.insert(t.id.as_str()) {
                return Err(reject(dir, "duplicate", format!("page {} tab {}", pg.id, t.id)));
            }
        }
    }
    for st in &c.settings {
        let options_ok = match st.ty {
            SettingType::Enum => st.options.as_ref().is_some_and(|o| !o.is_empty()),
            _ => st.options.is_none(),
        };
        let uses = |i: &str| m.uses_raw.as_ref().and_then(serde_json::Value::as_array).is_some_and(|u| u.iter().any(|x| x.as_str() == Some(i)));
        let kinds_ok = match (st.ty, &st.kinds) {
            (SettingType::Resource, Some(ks)) => {
                st.default.is_empty()
                    && !ks.is_empty()
                    && ks.iter().all(|k| match k.strip_prefix("@implements:") {
                        Some(i) => valid_interface(i) && uses(i),
                        None => Registry::split(k).is_some_and(|(pid, short)| valid_id(pid) && valid_short(short)) || (valid_short(k) && has_kind(k)),
                    })
            }
            (SettingType::Resource, None) => false,
            (_, k) => k.is_none(),
        };
        if !options_ok || !kinds_ok || !st.accepts(&st.default) {
            return Err(reject(dir, "badSetting", st.name.clone()));
        }
    }
    for t in &c.trees {
        if let Some(p) = &t.page {
            if !has_page(p) {
                return Err(reject(dir, "unknownPage", format!("tree {} page {p}", t.id)));
            }
        }
        for x in &t.toolbar {
            if !has_cmd(x) {
                return Err(reject(dir, "unknownCommand", format!("tree {} command {x}", t.id)));
            }
        }
    }
    for n in &c.menus.new {
        if !c.kinds.iter().any(|k| &k.id == n) {
            return Err(reject(dir, "unknownKind", format!("menus.new {n}")));
        }
    }

    if let Some(r) = &m.upgrades_from {
        if semver::VersionReq::parse(r).is_err() {
            return Err(reject(dir, "badUpgradesFrom", r.clone()));
        }
    }
    if let Some(n) = &m.requires.network {
        for h in &n.hosts {
            if !valid_host_pattern(h) {
                return Err(reject(dir, "badHost", h.clone()));
            }
        }
        if let Some(s) = n.session_storage.as_deref().filter(|s| !matches!(*s, "memory" | "keychain")) {
            return Err(reject(dir, "badSessionStorage", s.to_string()));
        }
    }
    if let Some(sec) = &m.requires.secrets {
        for n in &sec.names {
            if !valid_secret_name(n) {
                return Err(reject(dir, "badSecretName", n.clone()));
            }
        }
    }
    for k in &c.kinds {
        for (name, f) in &k.fields {
            use DeclType as F;
            if f.secrets && (f.grants.is_some() || !matches!(f.ty, F::Text | F::Longtext | F::Code)) {
                return Err(reject(dir, "badSecretsField", format!("kind {} field {name}", k.id)));
            }
            // Round 5: `refs` only on text fields, never together with `grants` (a reference is not
            // a grant); a single-reference field carries no other marks.
            if (f.refs && (f.grants.is_some() || !matches!(f.ty, F::Text | F::Longtext | F::Code)))
                || (f.ty == F::Ref && (f.refs || f.grants.is_some()))
            {
                return Err(reject(dir, "badRefsField", format!("kind {} field {name}", k.id)));
            }
            // D484 §16: an attachment field takes images and carries no other marks; `accept` is for it only.
            // Stage 6 §8.2 (D574): `file` also takes documents (a PDF, a spreadsheet, JSON, XML).
            if (f.ty == F::Attachment && (f.refs || f.secrets || f.grants.is_some() || f.accept.is_empty() || f.accept.iter().any(|a| a != "image" && a != "file")))
                || (f.ty != F::Attachment && !f.accept.is_empty())
            {
                return Err(reject(dir, "badAttachmentField", format!("kind {} field {name}", k.id)));
            }
            match f.grants.as_deref() {
                None => {}
                Some("network") if matches!(f.ty, DeclType::Text | DeclType::Rows) => {
                    if !m.requires.network.as_ref().is_some_and(|n| n.from_resources) {
                        return Err(reject(dir, "grantsUndeclared", format!("kind {} field {name}", k.id)));
                    }
                }
                Some(g) => return Err(reject(dir, "badGrants", format!("kind {} field {name}: {g}", k.id))),
            }
        }
    }
    // D331: programs by name; system ones without a path, the plugin's own with one inside the package.
    let mut names = HashSet::new();
    for pr in &m.requires.programs {
        let bad = |why: &str| reject(dir, "badPrograms", format!("{}: {why}", pr.name));
        if !valid_program_name(&pr.name) {
            return Err(bad("name"));
        }
        if !names.insert(pr.name.as_str()) {
            return Err(bad("duplicate"));
        }
        if let Some(sp) = &pr.search_paths {
            if pr.source != PROGRAM_SYSTEM || sp.len() > MAX_SEARCH_PATHS || !sp.iter().all(|p| valid_search_path(p)) {
                return Err(bad("searchPaths"));
            }
        }
        match (pr.source.as_str(), &pr.path) {
            (PROGRAM_SYSTEM, None) => {}
            (PROGRAM_SYSTEM, Some(_)) => return Err(bad("a system program has no path")),
            (PROGRAM_PLUGIN, Some(rel)) => {
                if package_program(dir, rel).is_none() {
                    return Err(bad("path"));
                }
            }
            (PROGRAM_PLUGIN, None) => return Err(bad("path missing")),
            _ => return Err(bad("source")),
        }
    }
    let mut evs = HashSet::new();
    for e in &c.events {
        if !EVENTS.contains(&e.as_str()) || !evs.insert(e.as_str()) {
            return Err(reject(dir, "badEvents", e.clone()));
        }
    }
    let mut acts = HashSet::new();
    for a in &m.activation {
        if !ACTIVATIONS.contains(&a.as_str()) || !acts.insert(a.as_str()) {
            return Err(reject(dir, "badActivation", a.clone()));
        }
    }
    let mut locales = BTreeMap::new();
    if !c.locales.is_empty() && !c.locales.contains_key("en-US") {
        return Err(reject(dir, "localeMissing", "en-US"));
    }
    for (loc, rel) in &c.locales {
        let p = inside(dir, rel).ok_or_else(|| reject(dir, "badLocale", format!("{loc}: {rel}")))?;
        let table: BTreeMap<String, String> = std::fs::read(&p)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or_else(|| reject(dir, "badLocale", format!("{loc}: {rel}")))?;
        locales.insert(loc.clone(), table);
    }

    let languages = parse_languages(dir, &m)?;
    let mut startups = c.pages.iter().filter(|p| p.startup);
    if let Some(pg) = startups.next() {
        if startups.next().is_some() {
            return Err(reject(dir, "badStartup", "more than one startup page"));
        }
        let used = c.kinds.iter().any(|k| k.page.as_deref() == Some(pg.id.as_str()))
            || c.trees.iter().any(|t| t.page.as_deref() == Some(pg.id.as_str()));
        if used {
            return Err(reject(dir, "badStartup", format!("page {} is not standalone", pg.id)));
        }
    }

    let mut m = m;
    m.languages = languages;
    m.deps = deps;
    m.exported = exported;
    m.exported_trees = exported_trees;
    m.exported_pages = exported_pages;
    m.exported_actions = exported_actions;
    m.implements = implements;
    m.uses = uses;
    Ok(Plugin { id: m.id.clone(), version: m.version.clone(), dir: dir.to_path_buf(), manifest_hash, manifest: m, locales, signing: onedesk_formats::Signing::Unsigned })
}

/// A BCP 47 tag as the manifest may write it: letters, digits and `-` (not first, last or twice
/// in a row), at most 35 characters.
pub fn valid_locale(l: &str) -> bool {
    !l.is_empty()
        && l.len() <= MAX_LOCALE_LEN
        && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !l.starts_with('-')
        && !l.ends_with('-')
        && !l.contains("--")
}

/// Round 11 (D379): `contributes.languages` — `{ "locale", "name", "shell" }` each, nothing else;
/// `shell` a `.json` file inside the package (links followed); no `locale` twice.
fn parse_languages(dir: &Path, m: &Manifest) -> Result<Vec<LanguageDecl>, Rejection> {
    let bad = |why: String| reject(dir, "badLanguages", why);
    let Some(raw) = &m.contributes.languages_raw else { return Ok(vec![]) };
    let list = raw.as_array().ok_or_else(|| bad("not a list".into()))?;
    if list.len() > MAX_LANGUAGES {
        return Err(bad("too many".into()));
    }
    let mut out: Vec<LanguageDecl> = Vec::new();
    for item in list {
        let o = item.as_object().ok_or_else(|| bad(format!("not an object: {item}")))?;
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "locale" | "name" | "shell")) {
            return Err(bad(format!("unknown field {k}")));
        }
        let text = |k: &str| o.get(k).and_then(serde_json::Value::as_str).map(String::from).ok_or_else(|| bad(format!("{k} missing")));
        let (locale, name, shell) = (text("locale")?, text("name")?, text("shell")?);
        if !valid_locale(&locale) {
            return Err(bad(format!("locale {locale}")));
        }
        if name.trim().is_empty() || name.chars().count() > MAX_LANGUAGE_NAME {
            return Err(bad(format!("{locale}: name")));
        }
        let ok_file = shell.ends_with(".json") && package_program(dir, &shell).is_some_and(|p| p.is_file());
        if !ok_file {
            return Err(bad(format!("{locale}: shell {shell}")));
        }
        if out.iter().any(|l| l.locale.eq_ignore_ascii_case(&locale)) {
            return Err(bad(format!("{locale}: duplicate")));
        }
        out.push(LanguageDecl { locale, name, shell });
    }
    Ok(out)
}

/// Round 7 (D342): `depends` is a list of `{ "id", "version" }`; not itself, no repeats, a valid range.
fn parse_depends(dir: &Path, m: &Manifest) -> Result<Vec<Depend>, Rejection> {
    let bad = |why: String| reject(dir, "badDepends", why);
    let Some(raw) = &m.depends_raw else { return Ok(vec![]) };
    let list = raw.as_array().ok_or_else(|| bad("not a list".into()))?;
    if list.len() > MAX_DEPENDS {
        return Err(bad("too many".into()));
    }
    let mut out: Vec<Depend> = Vec::new();
    for e in list {
        let o = e.as_object().ok_or_else(|| bad("entry is not an object".into()))?;
        if let Some(k) = o.keys().find(|k| *k != "id" && *k != "version") {
            return Err(bad(format!("unknown field {k}")));
        }
        let id = o.get("id").and_then(serde_json::Value::as_str).ok_or_else(|| bad("id missing".into()))?;
        let range = o.get("version").and_then(serde_json::Value::as_str).ok_or_else(|| bad(format!("{id}: version missing")))?;
        if !valid_id(id) {
            return Err(bad(format!("bad id {id}")));
        }
        if id == m.id {
            return Err(bad("depends on itself".into()));
        }
        if out.iter().any(|d| d.id == id) {
            return Err(bad(format!("{id} twice")));
        }
        let req = semver::VersionReq::parse(range).map_err(|_| bad(format!("{id}: range {range}")))?;
        out.push(Depend { id: id.into(), range: range.into(), req });
    }
    Ok(out)
}

/// What `exports` lists (round 7 kinds; round 8 trees and pages).
type Exports = (Vec<ExportKind>, Vec<String>, Vec<String>, Vec<String>);

/// Round 7 (D342): `exports.kinds[]` names this plugin's own kinds, each once, with `actions` / `read`.
/// Round 8 (D356–D357): `exports.trees[]` its own stored trees, `exports.pages[]` its own pages,
/// each `{ "id" }`, each once.
fn parse_exports(dir: &Path, m: &Manifest) -> Result<Exports, Rejection> {
    let bad = |why: String| reject(dir, "badExports", why);
    let Some(raw) = &m.exports_raw else { return Ok((vec![], vec![], vec![], vec![])) };
    let o = raw.as_object().ok_or_else(|| bad("not an object".into()))?;
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "kinds" | "trees" | "pages" | "actions")) {
        return Err(bad(format!("unknown field {k}")));
    }
    let list = |name: &str| -> Result<Vec<serde_json::Value>, Rejection> {
        match o.get(name) {
            None => Ok(vec![]),
            Some(v) => v.as_array().cloned().ok_or_else(|| bad(format!("{name} is not a list"))),
        }
    };
    let mut out: Vec<ExportKind> = Vec::new();
    for e in list("kinds")? {
        let o = e.as_object().ok_or_else(|| bad("entry is not an object".into()))?;
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "id" | "actions" | "read")) {
            return Err(bad(format!("unknown field {k}")));
        }
        let id = o.get("id").and_then(serde_json::Value::as_str).ok_or_else(|| bad("id missing".into()))?;
        let flag = |name: &str| -> Result<bool, Rejection> {
            match o.get(name) {
                None => Ok(false),
                Some(v) => v.as_bool().ok_or_else(|| bad(format!("{id}: {name} is not true/false"))),
            }
        };
        let (actions, read) = (flag("actions")?, flag("read")?);
        if !m.contributes.kinds.iter().any(|k| k.id == id) {
            return Err(bad(format!("{id} is not its own kind")));
        }
        if out.iter().any(|x| x.id == id) {
            return Err(bad(format!("{id} twice")));
        }
        out.push(ExportKind { id: id.into(), actions, read });
    }
    let ids = |name: &str, ok: &dyn Fn(&str) -> bool| -> Result<Vec<String>, Rejection> {
        let mut ids: Vec<String> = Vec::new();
        for e in list(name)? {
            let o = e.as_object().ok_or_else(|| bad(format!("{name}: entry is not an object")))?;
            if let Some(k) = o.keys().find(|k| *k != "id") {
                return Err(bad(format!("{name}: unknown field {k}")));
            }
            let id = o.get("id").and_then(serde_json::Value::as_str).ok_or_else(|| bad(format!("{name}: id missing")))?;
            if !ok(id) {
                return Err(bad(format!("{name}: {id} is not its own")));
            }
            if ids.iter().any(|x| x == id) {
                return Err(bad(format!("{name}: {id} twice")));
            }
            ids.push(id.into());
        }
        Ok(ids)
    };
    let c = &m.contributes;
    // D356: only its own stored trees (a provided tree has no resources to put a kind into).
    let trees = ids("trees", &|id| c.trees.iter().any(|t| t.id == id && t.source == TreeSource::Stored))?;
    let pages = ids("pages", &|id| c.pages.iter().any(|p| p.id == id))?;
    // D413: `actions` is a list of its own action ids (plain strings), each once.
    let mut actions: Vec<String> = Vec::new();
    for e in list("actions")? {
        let id = e.as_str().ok_or_else(|| bad("actions: entry is not an action id".into()))?;
        let Some(a) = c.actions.iter().find(|a| a.id == id) else { return Err(bad(format!("actions: {id} is not its own"))) };
        // D417: an action that asks before running is never run by another plugin.
        if a.confirm.is_some() {
            return Err(bad(format!("actions: {id} asks for confirmation")));
        }
        if actions.iter().any(|x| x == id) {
            return Err(bad(format!("actions: {id} twice")));
        }
        actions.push(id.into());
    }
    Ok((out, trees, pages, actions))
}

/// Round 18 (X5): `contributes.resultActions` — unique ids, `outputTypes` a non-empty set, `action`
/// one of its own actions without `kinds` (`badResultActions`).
fn check_result_actions(dir: &Path, m: &Manifest) -> Result<(), Rejection> {
    let bad = |why: String| reject(dir, "badResultActions", why);
    let mut seen: HashSet<&str> = HashSet::new();
    for r in &m.contributes.result_actions {
        if !valid_short(&r.id) || !seen.insert(r.id.as_str()) {
            return Err(bad(format!("id {}", r.id)));
        }
        if r.output_types.is_empty() || r.output_types.iter().enumerate().any(|(i, t)| r.output_types[..i].contains(t)) {
            return Err(bad(format!("{}: outputTypes", r.id)));
        }
        match m.contributes.actions.iter().find(|a| a.id == r.action) {
            Some(a) if a.kinds.is_none() => {}
            _ => return Err(bad(format!("{}: action {}", r.id, r.action))),
        }
    }
    Ok(())
}

pub(crate) fn valid_ai_name(n: &str, max: usize) -> bool {
    let mut c = n.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && n.len() <= max
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Round 19: a parameter declaration (`ParamDecl`) of an AI action.
fn check_ai_params(params: &[AiParam], bad: &dyn Fn(String) -> Rejection, what: &str) -> Result<(), Rejection> {
    if params.len() > 32 {
        return Err(bad(format!("{what}: too many params")));
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for p in params {
        if !valid_ai_name(&p.name, 64) || !seen.insert(p.name.as_str()) {
            return Err(bad(format!("{what}: param {}", p.name)));
        }
        match p.ty.as_str() {
            "text" | "number" | "boolean" => {}
            "enum" if p.options.as_ref().is_some_and(|o| !o.is_empty()) => {}
            t => return Err(bad(format!("{what}: param {} type {t}", p.name))),
        }
    }
    Ok(())
}

/// Round 19 (D448): JSON Schema subset an `aiTools` entry may use.
fn check_schema(v: &serde_json::Value, top: bool) -> Result<(), String> {
    let o = v.as_object().ok_or("schema is not an object")?;
    for (k, x) in o {
        match k.as_str() {
            "type" => {
                let t = x.as_str().ok_or("type")?;
                if !matches!(t, "object" | "string" | "number" | "integer" | "boolean" | "array") {
                    return Err(format!("type {t}"));
                }
                if top && t != "object" {
                    return Err("top level must be an object".into());
                }
            }
            "properties" => {
                for (_, sub) in x.as_object().ok_or("properties")? {
                    check_schema(sub, false)?;
                }
            }
            "items" => check_schema(x, false)?,
            "required" => {
                if !x.as_array().is_some_and(|a| a.iter().all(|s| s.is_string())) {
                    return Err("required".into());
                }
            }
            "additionalProperties" => {
                if !x.is_boolean() {
                    return Err("additionalProperties".into());
                }
            }
            "enum" => {
                if !x.is_array() {
                    return Err("enum".into());
                }
            }
            "minimum" | "maximum" => {
                if !x.is_number() {
                    return Err(k.clone());
                }
            }
            "minLength" | "maxLength" => {
                if !x.is_u64() {
                    return Err(k.clone());
                }
            }
            "description" | "default" | "title" => {}
            other => return Err(format!("keyword {other}")),
        }
    }
    if top && o.get("type").and_then(|t| t.as_str()) != Some("object") {
        return Err("top level must be an object".into());
    }
    Ok(())
}

/// Round 19 (D448): `actions[].ai` and `contributes.aiTools` (`badAiAction`, `badAiTools`).
fn check_ai(dir: &Path, m: &Manifest) -> Result<(), Rejection> {
    let bad = |why: String| reject(dir, "badAiAction", why);
    for a in &m.contributes.actions {
        let Some(ai) = &a.ai else { continue };
        if !ai.read_only {
            return Err(bad(format!("{}: readOnly must be true", a.id)));
        }
        if a.confirm.is_some() {
            return Err(bad(format!("{}: an AI action has no confirm", a.id)));
        }
        check_ai_params(&ai.params, &bad, &a.id)?;
        if let Some(d) = &ai.describe {
            match m.contributes.actions.iter().find(|x| &x.id == d) {
                Some(t) if t.ai.as_ref().is_none_or(|x| x.describe.is_none()) && *d != a.id => {}
                _ => return Err(bad(format!("{}: describe {d}", a.id))),
            }
        }
    }
    let bad = |why: String| reject(dir, "badAiTools", why);
    let mut seen: HashSet<&str> = HashSet::new();
    for t in &m.contributes.ai_tools {
        if !valid_ai_name(&t.name, 40) || t.name.contains("__") || t.name.starts_with('_') || !t.name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) || t.name.chars().any(|c| c.is_ascii_uppercase()) || !seen.insert(t.name.as_str()) {
            return Err(bad(format!("name {}", t.name)));
        }
        check_schema(&t.input_schema, true).map_err(|e| bad(format!("{}: inputSchema: {e}", t.name)))?;
        match m.contributes.actions.iter().find(|a| a.id == t.action) {
            Some(a) if a.kinds.is_none() && a.ai.is_some() => {}
            _ => return Err(bad(format!("{}: action {}", t.name, t.action))),
        }
    }
    Ok(())
}

/// Round 18 (X15): an interface name is `name/version`: `[a-z0-9._-]+/[0-9]+`.
pub fn valid_interface(n: &str) -> bool {
    n.len() <= 128
        && n.split_once('/').is_some_and(|(name, v)| {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'))
                && !v.is_empty()
                && v.len() <= 6
                && v.chars().all(|c| c.is_ascii_digit())
        })
}

type Interfaces = (BTreeMap<String, Implements>, Vec<String>);

/// Round 18 (X15): `implements` and `uses` (`badImplements`). Every listed action must be one of
/// its `exports.actions`; `kind` one of its own kinds.
fn parse_interfaces(dir: &Path, m: &Manifest, exported_actions: &[String]) -> Result<Interfaces, Rejection> {
    let bad = |why: String| reject(dir, "badImplements", why);
    let mut implements = BTreeMap::new();
    if let Some(raw) = &m.implements_raw {
        let o = raw.as_object().ok_or_else(|| bad("implements is not an object".into()))?;
        for (name, v) in o {
            if !valid_interface(name) {
                return Err(bad(format!("interface name {name}")));
            }
            let e = v.as_object().ok_or_else(|| bad(format!("{name}: not an object")))?;
            if let Some(k) = e.keys().find(|k| !matches!(k.as_str(), "actions" | "kind" | "kinds")) {
                return Err(bad(format!("{name}: unknown field {k}")));
            }
            let list = e.get("actions").and_then(serde_json::Value::as_array).ok_or_else(|| bad(format!("{name}: actions is not a list")))?;
            if list.is_empty() {
                return Err(bad(format!("{name}: no actions")));
            }
            let mut actions: Vec<String> = Vec::new();
            for a in list {
                let a = a.as_str().ok_or_else(|| bad(format!("{name}: action is not text")))?;
                if !exported_actions.iter().any(|x| x == a) {
                    return Err(bad(format!("{name}: action {a} is not exported")));
                }
                if actions.iter().any(|x| x == a) {
                    return Err(bad(format!("{name}: action {a} twice")));
                }
                actions.push(a.into());
            }
            let kind = match e.get("kind") {
                None => None,
                Some(k) => {
                    let k = k.as_str().ok_or_else(|| bad(format!("{name}: kind is not text")))?;
                    if !m.contributes.kinds.iter().any(|x| x.id == k) {
                        return Err(bad(format!("{name}: {k} is not its own kind")));
                    }
                    Some(k.to_string())
                }
            };
            let mut kinds: Vec<String> = Vec::new();
            if let Some(list) = e.get("kinds") {
                for k in list.as_array().ok_or_else(|| bad(format!("{name}: kinds is not a list")))? {
                    let k = k.as_str().ok_or_else(|| bad(format!("{name}: kind is not text")))?;
                    if !m.contributes.kinds.iter().any(|x| x.id == k) {
                        return Err(bad(format!("{name}: {k} is not its own kind")));
                    }
                    if kinds.iter().any(|x| x == k) || kind.as_deref() == Some(k) {
                        return Err(bad(format!("{name}: kind {k} twice")));
                    }
                    kinds.push(k.to_string());
                }
            }
            implements.insert(name.clone(), Implements { actions, kind, kinds });
        }
    }
    let mut uses: Vec<String> = Vec::new();
    if let Some(raw) = &m.uses_raw {
        for u in raw.as_array().ok_or_else(|| bad("uses is not a list".into()))? {
            let u = u.as_str().filter(|u| valid_interface(u)).ok_or_else(|| bad("uses: bad interface name".into()))?;
            if uses.iter().any(|x| x == u) {
                return Err(bad(format!("uses: {u} twice")));
            }
            uses.push(u.into());
        }
    }
    Ok((implements, uses))
}

/// Round 7 (D342): `requires.plugins` is `{ "install": true|false }`.
fn check_requires_plugins(dir: &Path, m: &Manifest) -> Result<(), Rejection> {
    let Some(raw) = &m.requires.plugins else { return Ok(()) };
    let ok = raw.as_object().is_some_and(|o| o.keys().all(|k| k == "install") && o.get("install").is_none_or(serde_json::Value::is_boolean));
    if ok {
        Ok(())
    } else {
        Err(reject(dir, "badPlugins", raw.to_string()))
    }
}

#[derive(Default)]
struct RegState {
    /// id → every installed version, ascending. Entries are leaked once per (id, version, manifest):
    /// they are tiny, live for the process, and let callers hold `&'static Plugin` across awaits.
    all: BTreeMap<String, Vec<&'static Plugin>>,
    rejected: Vec<Rejection>,
    /// Stage 1 (D-5): `.publishers.json` as read with the folder.
    publishers: crate::publishers::Publishers,
}

/// Every valid plugin version under the plugins folder, the active version of each, and what was refused.
#[derive(Default)]
pub struct Registry {
    root: PathBuf,
    state: std::sync::RwLock<RegState>,
    /// id → active version (set by the kernel from the workspace's plugin state).
    active: std::sync::RwLock<HashMap<String, String>>,
}

/// Versions added and removed by a rescan.
#[derive(Debug, Default)]
pub struct RescanDiff {
    pub added: Vec<(String, String)>,
    pub removed: Vec<(String, String)>,
}

/// D364: the manifest cache the main process keeps at `<plugins>/.index` (the kernel only reads it).
pub const INDEX_FILE: &str = ".index";
/// The only cache format the kernel knows (stage 1: version 2, with each version's signature).
pub const INDEX_VERSION: u64 = 2;

#[derive(Deserialize)]
struct IndexFile {
    version: u64,
    #[serde(default)]
    entries: Vec<IndexEntry>,
}

/// One package in `.index`. `mtime` and `size` are the main process's business.
#[derive(Deserialize)]
struct IndexEntry {
    dir: String,
    #[serde(default)]
    manifest: Option<String>,
    #[serde(default)]
    error: Option<String>,
    /// Stage 1: the signature as the main process checked it.
    #[serde(default)]
    signing: Option<crate::publishers::StoredSigning>,
}

/// `<plugins>/.index`, when it is there and readable as version 2. Missing → `None` (scan the
/// folder); present but unreadable, not JSON or another version → also `None`, with a log line:
/// the folder is the truth, the cache only saves reading it.
fn read_index(root: &Path) -> Option<Vec<IndexEntry>> {
    let path = root.join(INDEX_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            eprintln!("onedesk: {} unreadable ({e}); scanning the plugins folder", path.display());
            return None;
        }
    };
    match serde_json::from_slice::<IndexFile>(&bytes) {
        Ok(f) if f.version == INDEX_VERSION => Some(f.entries),
        Ok(f) => {
            eprintln!("onedesk: {} has version {}; scanning the plugins folder", path.display(), f.version);
            None
        }
        Err(e) => {
            eprintln!("onedesk: {} is not a valid cache ({e}); scanning the plugins folder", path.display());
            None
        }
    }
}

/// `<id>/<version>` of an index entry as a folder under `root`: exactly two plain parts, neither
/// hidden (anything else is not a package the kernel loads).
fn index_dir(root: &Path, rel: &str) -> Option<PathBuf> {
    let parts: Vec<&str> = rel.split('/').collect();
    let plain = |p: &&str| !p.is_empty() && !p.starts_with('.') && *p != ".." && !p.contains('\\');
    (parts.len() == 2 && parts.iter().all(plain)).then(|| root.join(parts[0]).join(parts[1]))
}

/// Round 9 (start-up with many packages): validates packages on several threads, keeping order.
fn in_parallel<T: Send, R: Send>(items: Vec<T>, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(8);
    if threads < 2 || items.len() < 64 {
        return items.into_iter().map(f).collect();
    }
    let per = items.len().div_ceil(threads);
    let mut chunks: Vec<Vec<T>> = Vec::new();
    let mut it = items.into_iter().peekable();
    while it.peek().is_some() {
        chunks.push(it.by_ref().take(per).collect());
    }
    let f = &f;
    std::thread::scope(|s| {
        let handles: Vec<_> = chunks.into_iter().map(|c| s.spawn(move || c.into_iter().map(f).collect::<Vec<R>>())).collect();
        handles.into_iter().flat_map(|h| h.join().expect("package check thread")).collect()
    })
}

fn read_root(root: &Path, old: &BTreeMap<String, Vec<&'static Plugin>>) -> (BTreeMap<String, Vec<&'static Plugin>>, Vec<Rejection>, crate::publishers::Publishers) {
    let mut all: BTreeMap<String, Vec<&'static Plugin>> = BTreeMap::new();
    let mut rejected = Vec::new();
    // Stage 1 (D-5, design §4.5): a version copied in by hand is loaded only if its signature meets rules 2–5.
    let publishers = crate::publishers::read(root).unwrap_or_default();
    let records = publishers.plugins.clone();
    let mut add = |res: Result<Plugin, Rejection>| match res {
        Ok(p) => {
            if let Some(r) = crate::publishers::load_refusal(&p.version, &p.signing, records.get(&p.id)) {
                let detail = r.params.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ");
                rejected.push(reject(&p.dir, r.reason, detail));
                return;
            }
            let reuse = old
                .get(&p.id)
                .and_then(|vs| vs.iter().find(|o| o.version == p.version && o.manifest_hash == p.manifest_hash && o.signing == p.signing))
                .copied();
            let leaked: &'static Plugin = reuse.unwrap_or_else(|| Box::leak(Box::new(p)));
            all.entry(leaked.id.clone()).or_default().push(leaked);
        }
        Err(r) => rejected.push(r),
    };
    if let Some(entries) = read_index(root) {
        // D364: with a cache, no folder is listed and no `manifest.json` opened; the manifests
        // are validated here exactly as if read from the folders.
        let mut seen = HashSet::new();
        type Job = (PathBuf, Option<String>, Option<String>, Option<crate::publishers::StoredSigning>);
        let mut jobs: Vec<Job> = Vec::new();
        for e in entries {
            let Some(vdir) = index_dir(root, &e.dir) else {
                eprintln!("onedesk: {} entry {:?} is not <id>/<version>; ignored", INDEX_FILE, e.dir);
                continue;
            };
            if !seen.insert(vdir.clone()) {
                continue;
            }
            jobs.push((vdir, e.manifest, e.error, e.signing));
        }
        for res in in_parallel(jobs, |(vdir, manifest, error, signing)| match manifest {
            Some(text) => parse_package(&vdir, text.as_bytes(), true).map(|mut p| {
                p.signing = match &signing {
                    Some(s) => s.to_signing(),
                    None => crate::publishers::signing_of_folder(&vdir),
                };
                p
            }),
            None => Err(reject(&vdir, "noManifest", error.unwrap_or_else(|| "unreadable".into()))),
        }) {
            add(res);
        }
    } else {
        let dirs = |p: &Path| -> Vec<PathBuf> {
            let mut v: Vec<PathBuf> = std::fs::read_dir(p)
                // Review #4: a symbolic link is not a package folder (the main process's cache
                // does not follow them either), at the id level and the version level.
                .map(|rd| {
                    rd.filter_map(|e| e.ok()).filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()
                })
                .unwrap_or_default();
            v.sort();
            v
        };
        let mut vdirs = Vec::new();
        for id_dir in dirs(root) {
            // `.removed`, `.index` and other dot folders belong to the main process.
            if id_dir.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                continue;
            }
            for vdir in dirs(&id_dir) {
                // Temporary or hidden folders (`.tmp`, `.removed`…) are the main process's (#13).
                if vdir.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                    continue;
                }
                vdirs.push(vdir);
            }
        }
        for res in in_parallel(vdirs, |vdir| load_package(&vdir)) {
            add(res);
        }
    }
    for vs in all.values_mut() {
        vs.sort_by_key(|p| p.semver());
    }
    (all, rejected, publishers)
}

impl Registry {
    pub fn scan(root: &Path) -> Registry {
        let (all, rejected, publishers) = read_root(root, &BTreeMap::new());
        Registry { root: root.to_path_buf(), state: std::sync::RwLock::new(RegState { all, rejected, publishers }), active: Default::default() }
    }

    /// Reads the folder again (plugin.rescan); returns which versions appeared and went.
    pub fn rescan(&self) -> RescanDiff {
        let old = self.state.read().unwrap().all.clone();
        let (all, rejected, publishers) = read_root(&self.root, &old);
        let key = |m: &BTreeMap<String, Vec<&'static Plugin>>| -> BTreeSet<(String, String)> {
            m.values().flatten().map(|p| (p.id.clone(), p.version.clone())).collect()
        };
        let (before, after) = (key(&old), key(&all));
        *self.state.write().unwrap() = RegState { all, rejected, publishers };
        RescanDiff {
            added: after.difference(&before).cloned().collect(),
            removed: before.difference(&after).cloned().collect(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Stage 1 (D-5): the publisher recorded for plugin `id`, as read with the folder.
    pub fn publisher(&self, id: &str) -> Option<crate::publishers::Record> {
        self.state.read().unwrap().publishers.plugins.get(id).cloned()
    }

    pub fn ids(&self) -> Vec<String> {
        self.state.read().unwrap().all.keys().cloned().collect()
    }

    /// Installed versions of a plugin, ascending.
    pub fn versions(&self, id: &str) -> Vec<&'static Plugin> {
        self.state.read().unwrap().all.get(id).cloned().unwrap_or_default()
    }

    pub fn version(&self, id: &str, version: &str) -> Option<&'static Plugin> {
        self.versions(id).into_iter().find(|p| p.version == version)
    }

    pub fn set_active(&self, id: &str, version: Option<&str>) {
        let mut a = self.active.write().unwrap();
        match version {
            Some(v) => {
                a.insert(id.to_string(), v.to_string());
            }
            None => {
                a.remove(id);
            }
        }
    }

    pub fn active_version(&self, id: &str) -> Option<String> {
        self.active.read().unwrap().get(id).cloned()
    }

    /// The active version (the one used for new resources, trees, commands, settings).
    pub fn plugin(&self, id: &str) -> Option<&'static Plugin> {
        let vs = self.versions(id);
        match self.active.read().unwrap().get(id) {
            Some(v) => vs.into_iter().find(|p| &p.version == v),
            None => vs.last().copied(),
        }
    }

    /// The active version of every plugin, by id.
    pub fn plugins(&self) -> Vec<&'static Plugin> {
        self.ids().iter().filter_map(|id| self.plugin(id)).collect()
    }

    pub fn rejected(&self) -> Vec<Rejection> {
        self.state.read().unwrap().rejected.clone()
    }

    /// Splits `<pluginId>:<name>` (plugin ids contain no `:`).
    pub fn split(full: &str) -> Option<(&str, &str)> {
        full.split_once(':')
    }

    pub fn kind(&self, full: &str) -> Option<(&'static Plugin, &'static KindDecl)> {
        let (pid, k) = Self::split(full)?;
        let p = self.plugin(pid)?;
        Some((p, p.kind(k)?))
    }

    /// The kind as a given version declares it (a resource is handled by the version it is bound to).
    pub fn kind_at(&self, full: &str, version: Option<&str>) -> Option<(&'static Plugin, &'static KindDecl)> {
        let Some(v) = version else { return self.kind(full) };
        let (pid, k) = Self::split(full)?;
        let p = self.version(pid, v)?;
        Some((p, p.kind(k)?))
    }

    pub fn tree(&self, full: &str) -> Option<(&'static Plugin, &'static TreeDecl)> {
        let (pid, t) = Self::split(full)?;
        let p = self.plugin(pid)?;
        Some((p, p.tree(t)?))
    }

    /// Write rules of every kind of every installed version (tree and accepted children, full names).
    pub fn rules(&self) -> HashMap<String, KindRule> {
        let mut m = crate::pipeline::core_rules();
        let all = self.state.read().unwrap().all.clone();
        for p in all.values().flatten() {
            for k in &p.manifest.contributes.kinds {
                // A field protected by any installed version stays protected.
                let mut protected = k.protected_fields();
                if let Some(prev) = m.get(&p.full(&k.id)) {
                    protected.extend(prev.protected.iter().cloned());
                    protected.sort();
                    protected.dedup();
                }
                // Reference fields: those of any installed version (a resource may be bound to any).
                let (mut text_refs, mut ref_fields): (Vec<String>, Vec<String>) = (
                    k.fields.iter().filter(|(_, f)| f.text_refs()).map(|(n, _)| n.clone()).collect(),
                    k.fields.iter().filter(|(_, f)| f.ty == DeclType::Ref).map(|(n, _)| n.clone()).collect(),
                );
                let mut attachment_fields: Vec<String> = k.fields.iter().filter(|(_, f)| f.ty == DeclType::Attachment).map(|(n, _)| n.clone()).collect();
                if let Some(prev) = m.get(&p.full(&k.id)) {
                    text_refs.extend(prev.text_refs.iter().cloned());
                    ref_fields.extend(prev.ref_fields.iter().cloned());
                    attachment_fields.extend(prev.attachment_fields.iter().cloned());
                }
                attachment_fields.sort();
                attachment_fields.dedup();
                // Those that take images only (as this version says).
                let image_fields: Vec<String> =
                    k.fields.iter().filter(|(_, f)| f.ty == DeclType::Attachment && !f.accept.iter().any(|a| a == "file")).map(|(n, _)| n.clone()).collect();
                for v in [&mut text_refs, &mut ref_fields] {
                    v.sort();
                    v.dedup();
                }
                m.insert(
                    p.full(&k.id),
                    KindRule {
                        tree: k.tree.as_deref().map(|t| p.tree_ref(t)),
                        accepts: k.accepts.iter().map(|a| p.kind_ref(a)).collect(),
                        protected,
                        text_refs,
                        ref_fields,
                        attachment_fields,
                        image_fields,
                        // Any installed version that makes it a unit root does (the roots are fixed when made).
                        unit: k.unit || m.get(&p.full(&k.id)).is_some_and(|prev| prev.unit),
                        reader_layer: k.reader_layer || m.get(&p.full(&k.id)).is_some_and(|prev| prev.reader_layer),
                    },
                );
            }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn good() -> Value {
        json!({
            "id": "test.alpha", "version": "0.1.0", "apiVersion": "2", "name": "plugin.name", "icon": "box",
            "main": "main.js", "requires": { "files": true },
            "contributes": {
                "kinds": [{ "id": "item", "label": "kind.item", "icon": "box", "tree": "resources", "page": "editor",
                            "newName": "kind.item.new", "defaults": { "text": "" }, "draggable": true,
                            "accepts": [], "menu": ["dup"] }],
                "pages": [{ "id": "editor", "actions": [{ "id": "save", "role": "save", "label": "action.save" }] }],
                "trees": [{ "id": "disk", "label": "tree.disk", "icon": "folder", "source": "provided", "page": "editor",
                            "toolbar": ["plugin.grantFolder"] }],
                "commands": [{ "id": "dup", "label": "command.dup" }],
                "menus": { "new": ["item"] },
                "locales": { "en-US": "locales/en-US.json" }
            }
        })
    }

    fn write(root: &Path, folder_id: &str, folder_ver: &str, m: &Value) -> PathBuf {
        let dir = root.join(folder_id).join(folder_ver);
        std::fs::create_dir_all(dir.join("locales")).unwrap();
        std::fs::write(dir.join("manifest.json"), serde_json::to_vec(m).unwrap()).unwrap();
        std::fs::write(dir.join("main.js"), "export default { activate() {} };").unwrap();
        std::fs::write(dir.join("locales/en-US.json"), r#"{"kind.item":"Item"}"#).unwrap();
        dir
    }

    fn reason(m: Value) -> String {
        reason_in("test.alpha", "0.1.0", m)
    }

    fn reason_in(fid: &str, fver: &str, m: Value) -> String {
        let tmp = tempfile::tempdir().unwrap();
        let dir = write(tmp.path(), fid, fver, &m);
        match load_package(&dir) {
            Ok(_) => "ok".into(),
            Err(r) => r.reason,
        }
    }

    fn with(mut m: Value, path: &[&str], v: Value) -> Value {
        let parent: String = path[..path.len() - 1].iter().map(|p| format!("/{p}")).collect();
        let last = path[path.len() - 1];
        match m.pointer_mut(&parent).unwrap() {
            Value::Array(a) => a[last.parse::<usize>().unwrap()] = v,
            Value::Object(o) => {
                o.insert(last.to_string(), v);
            }
            _ => panic!("bad path"),
        }
        m
    }

    fn without(mut m: Value, key: &str) -> Value {
        m.as_object_mut().unwrap().remove(key);
        m
    }

    #[test]
    fn valid_manifest_loads_with_localized_labels() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = write(tmp.path(), "test.alpha", "0.1.0", &good());
        let p = load_package(&dir).unwrap();
        assert_eq!(p.label("kind.item"), Label::Localized(BTreeMap::from([("en-US".into(), "Item".into())])));
        assert_eq!(p.label("missing.key"), Label::Text("missing.key".into()));
    }

    #[test]
    fn round8_exports_trees_and_pages() {
        // An own stored tree and an own page.
        let m = with(good(), &["contributes", "trees"], json!([
            { "id": "disk", "label": "t", "icon": "folder", "source": "provided", "page": "editor" },
            { "id": "board", "label": "t", "icon": "folder", "source": "stored" }
        ]));
        let exp = |v: Value| with(m.clone(), &["exports"], v);
        assert_eq!(reason(exp(json!({ "trees": [{ "id": "board" }], "pages": [{ "id": "editor" }] }))), "ok");
        let tmp = tempfile::tempdir().unwrap();
        let p = load_package(&write(tmp.path(), "test.alpha", "0.1.0", &exp(json!({ "trees": [{ "id": "board" }], "pages": [{ "id": "editor" }] })))).unwrap();
        assert_eq!((p.manifest.exported_trees.clone(), p.manifest.exported_pages.clone()), (vec!["board".to_string()], vec!["editor".to_string()]));
        // Round 15 (D413): own action ids, as strings, each once.
        let acts = |v: Value| with(with(m.clone(), &["contributes", "actions"], json!([{ "id": "run", "label": "l", "output": "text" }])), &["exports"], v);
        assert_eq!(reason(acts(json!({ "actions": ["run"] }))), "ok");
        for bad in [json!({ "actions": ["nope"] }), json!({ "actions": ["run", "run"] }), json!({ "actions": [{ "id": "run" }] }), json!({ "actions": "run" })] {
            assert_eq!(reason(acts(bad.clone())), "badExports", "{bad}");
        }
        // D417: not one that asks for confirmation.
        let confirm = with(with(m.clone(), &["contributes", "actions"], json!([{ "id": "run", "label": "l", "output": "text", "confirm": "sure" }])), &["exports"], json!({ "actions": ["run"] }));
        assert_eq!(reason(confirm), "badExports");
        for bad in [
            json!({ "trees": [{ "id": "disk" }] }),
            json!({ "trees": [{ "id": "resources" }] }),
            json!({ "trees": [{ "id": "nope" }] }),
            json!({ "trees": [{ "id": "board" }, { "id": "board" }] }),
            json!({ "trees": [{ "id": "board", "write": true }] }),
            json!({ "trees": [{}] }),
            json!({ "trees": { "id": "board" } }),
            json!({ "trees": ["board"] }),
            json!({ "pages": [{ "id": "nope" }] }),
            json!({ "pages": [{ "id": "test.beta:editor" }] }),
            json!({ "pages": [{ "id": "editor" }, { "id": "editor" }] }),
            json!({ "pages": [{ "id": "editor", "x": 1 }] }),
        ] {
            assert_eq!(reason(exp(bad.clone())), "badExports", "{bad}");
        }
    }

    #[test]
    fn round8_full_name_tree_and_page() {
        let dep = with(good(), &["depends"], json!([{ "id": "test.beta", "version": "*" }]));
        let kind = |m: &Value, tree: Value, page: Value, accepts: Value| {
            with(m.clone(), &["contributes", "kinds", "0"], json!({ "id": "item", "label": "kind.item", "icon": "box",
                "tree": tree, "page": page, "accepts": accepts }))
        };
        // Each alone or both, when the plugin is in `depends`.
        assert_eq!(reason(kind(&dep, json!("test.beta:board"), json!("test.beta:card"), json!([]))), "ok");
        assert_eq!(reason(kind(&dep, json!("test.beta:board"), json!("editor"), json!(["item"]))), "ok");
        assert_eq!(reason(kind(&dep, json!("resources"), json!("test.beta:card"), json!([]))), "ok");
        // Not in `depends`.
        assert_eq!(reason(kind(&good(), json!("test.beta:board"), json!("editor"), json!([]))), "undeclaredDepend");
        assert_eq!(reason(kind(&good(), json!("resources"), json!("test.beta:card"), json!([]))), "undeclaredDepend");
        assert_eq!(reason(kind(&dep, json!("test.gamma:board"), json!("editor"), json!([]))), "undeclaredDepend");
        // Malformed names.
        assert_eq!(reason(kind(&dep, json!("test.beta:"), json!("editor"), json!([]))), "badName");
        assert_eq!(reason(kind(&dep, json!("resources"), json!("Bad Id:card"), json!([]))), "badName");
        // In another plugin's tree it accepts only its own kinds.
        assert_eq!(reason(kind(&dep, json!("test.beta:board"), json!("editor"), json!(["test.beta:card"]))), "unknownKind");
        assert_eq!(reason(kind(&dep, json!("test.beta:board"), json!("editor"), json!(["*"]))), "unknownKind");
        assert_eq!(reason(kind(&dep, json!("test.beta:board"), json!("editor"), json!(["test.alpha:item"]))), "ok");
        // Another plugin's page is a permission (`pages`), in the fingerprint; its tree is not.
        let tmp = tempfile::tempdir().unwrap();
        let both = load_package(&write(tmp.path(), "test.alpha", "0.1.0", &kind(&dep, json!("test.beta:board"), json!("test.beta:card"), json!([])))).unwrap();
        let tree_only = load_package(&write(tempfile::tempdir().unwrap().path(), "test.alpha", "0.1.0", &kind(&dep, json!("test.beta:board"), json!("editor"), json!([])))).unwrap();
        let plain = load_package(&write(tempfile::tempdir().unwrap().path(), "test.alpha", "0.1.0", &dep)).unwrap();
        assert!(both.permissions().contains("pages:test.beta:card"), "{:?}", both.permissions());
        assert_eq!(tree_only.permissions(), plain.permissions());
        assert_ne!(perm_fingerprint(&both.permissions()), perm_fingerprint(&plain.permissions()));
        let list = both.permission_list(|_| false);
        let pages = list.iter().find(|x| x.id == "pages").unwrap();
        assert_eq!(pages.detail, "test.beta:card");
        assert_eq!(both.tree_ref("test.beta:board"), "test.beta:board");
        assert_eq!(both.page_ref("test.beta:card"), ("test.beta".to_string(), "card".to_string()));
        assert_eq!(both.page_ref("editor"), ("test.alpha".to_string(), "editor".to_string()));
    }

    #[test]
    fn round7_depends_exports_and_requires_plugins() {
        let dep = |v: Value| with(good(), &["depends"], v);
        let ok = dep(json!([{ "id": "test.beta", "version": ">=0.1.0, <0.3.0" }]));
        assert_eq!(reason(ok.clone()), "ok");
        for bad in [
            json!({ "id": "test.beta" }),
            json!(["test.beta"]),
            json!([{ "id": "test.beta" }]),
            json!([{ "version": "1" }]),
            json!([{ "id": "test.beta", "version": "1", "optional": true }]),
            json!([{ "id": "Bad Id", "version": "1" }]),
            json!([{ "id": "test.alpha", "version": "1" }]),
            json!([{ "id": "test.beta", "version": "1" }, { "id": "test.beta", "version": "2" }]),
            json!([{ "id": "test.beta", "version": "not a range" }]),
            json!([{ "id": "test.beta", "version": 1 }]),
        ] {
            assert_eq!(reason(dep(bad.clone())), "badDepends", "{bad}");
        }
        let exp = |v: Value| with(good(), &["exports"], v);
        assert_eq!(reason(exp(json!({ "kinds": [{ "id": "item", "actions": true, "read": true }] }))), "ok");
        assert_eq!(reason(exp(json!({ "kinds": [] }))), "ok");
        for bad in [
            json!([]),
            json!({ "kinds": [], "outputs": [] }),
            json!({ "kinds": {} }),
            json!({ "kinds": [{ "id": "item", "write": true }] }),
            json!({ "kinds": [{ "id": "other", "read": true }] }),
            json!({ "kinds": [{ "id": "test.beta:item", "read": true }] }),
            json!({ "kinds": [{ "id": "item" }, { "id": "item" }] }),
            json!({ "kinds": [{ "id": "item", "read": "yes" }] }),
            json!({ "kinds": [{ "actions": true }] }),
        ] {
            assert_eq!(reason(exp(bad.clone())), "badExports", "{bad}");
        }
        let req = |v: Value| with(good(), &["requires", "plugins"], v);
        assert_eq!(reason(req(json!({ "install": true }))), "ok");
        assert_eq!(reason(req(json!({}))), "ok");
        for bad in [json!(true), json!({ "install": "yes" }), json!({ "install": true, "remove": true }), json!([])] {
            assert_eq!(reason(req(bad.clone())), "badPlugins", "{bad}");
        }
        // An action may name a kind of a plugin it depends on, by full name; nothing else.
        let action = |kinds: Value| {
            with(ok.clone(), &["contributes", "actions"], json!([{ "id": "count", "label": "a", "output": "text", "kinds": kinds }]))
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = write(tmp.path(), "test.alpha", "0.1.0", &action(json!(["test.beta:note", "item"])));
        let p = load_package(&dir).unwrap();
        assert_eq!(p.manifest.deps.len(), 1);
        assert!(p.permissions().contains("resources:test.beta:note"), "{:?}", p.permissions());
        assert_eq!(reason(action(json!(["test.gamma:note"]))), "unknownKind");
        assert_eq!(reason(action(json!(["test.alpha:item"]))), "unknownKind");
        // `read` enters the fingerprint; `depends` alone does not.
        let plain = load_package(&write(tempfile::tempdir().unwrap().path(), "test.alpha", "0.1.0", &good())).unwrap();
        let with_dep = load_package(&write(tempfile::tempdir().unwrap().path(), "test.alpha", "0.1.0", &ok)).unwrap();
        assert_eq!(perm_fingerprint(&plain.permissions()), perm_fingerprint(&with_dep.permissions()));
        assert_ne!(perm_fingerprint(&plain.permissions()), perm_fingerprint(&p.permissions()));
        let inst = load_package(&write(tempfile::tempdir().unwrap().path(), "test.alpha", "0.1.0", &req(json!({ "install": true })))).unwrap();
        assert!(inst.permissions().contains("plugins"));
        assert!(inst.manifest.requires.plugins_install());
    }

    #[test]
    fn manifest_rejects_each_kind_of_error() {
        assert_eq!(reason(with(good(), &["apiVersion"], json!("1"))), "apiVersion");
        assert_eq!(reason(with(good(), &["surprise"], json!(1))), "schema", "unknown top-level field");
        assert_eq!(reason(with(good(), &["contributes", "kinds", "0", "style"], json!("x"))), "schema");
        assert_eq!(reason(without(good(), "icon")), "schema", "missing field");
        assert_eq!(reason_in("test.other", "0.1.0", good()), "idMismatch");
        assert_eq!(reason_in("test.alpha", "0.2.0", good()), "versionMismatch");
        assert_eq!(reason_in("test.alpha", "x", with(good(), &["version"], json!("x"))), "badVersion");
        assert_eq!(reason_in("Bad:Id", "0.1.0", with(good(), &["id"], json!("Bad:Id"))), "badId");
        assert_eq!(reason(with(good(), &["main"], json!("../evil.js"))), "mainMissing");
        assert_eq!(reason(with(good(), &["main"], json!("nope.js"))), "mainMissing");
        assert_eq!(reason(with(good(), &["contributes", "kinds", "0", "page"], json!("nope"))), "unknownPage");
        assert_eq!(reason(with(good(), &["contributes", "kinds", "0", "tree"], json!("nope"))), "unknownTree");
        assert_eq!(reason(with(good(), &["contributes", "kinds", "0", "tree"], json!("disk"))), "unknownTree", "provided tree cannot hold kinds");
        assert_eq!(reason(with(good(), &["contributes", "kinds", "0", "menu"], json!(["nope"]))), "unknownCommand");
        assert_eq!(reason(with(good(), &["contributes", "kinds", "0", "accepts"], json!(["nope"]))), "unknownKind");
        // Stage 4 §8.1: a unit root holds other resources.
        let leaf = with(good(), &["contributes", "kinds", "0", "accepts"], json!([]));
        assert_eq!(reason(with(leaf, &["contributes", "kinds", "0", "unit"], json!(true))), "unitWithoutChildren");
        assert_eq!(reason(with(good(), &["contributes", "trees", "0", "toolbar"], json!(["nope"]))), "unknownCommand");
        assert_eq!(reason(with(good(), &["contributes", "trees", "0", "page"], json!("nope"))), "unknownPage");
        assert_eq!(reason(with(good(), &["contributes", "menus", "new"], json!(["nope"]))), "unknownKind");
        assert_eq!(reason(with(good(), &["contributes", "commands", "0", "id"], json!("a:b"))), "badName");
        assert_eq!(
            reason(with(good(), &["contributes", "pages"], json!([{ "id": "editor" }, { "id": "editor" }]))),
            "duplicate"
        );
        assert_eq!(reason(with(good(), &["contributes", "locales"], json!({ "zh-CN": "locales/en-US.json" }))), "localeMissing");
        assert_eq!(reason(with(good(), &["contributes", "locales"], json!({ "en-US": "locales/nope.json" }))), "badLocale");
        assert_eq!(reason(with(good(), &["contributes", "pages", "0", "actions", "0", "role"], json!("explode"))), "schema");
        // Round 3 (D284): actions, page run items, result tabs, settings.
        let run_item = json!([{ "id": "go", "role": "run", "label": "a" }]);
        assert_eq!(reason(with(good(), &["contributes", "pages", "0", "actions"], run_item)), "missingAction");
        let run_item = json!([{ "id": "go", "role": "run", "label": "a", "action": "nope" }]);
        assert_eq!(reason(with(good(), &["contributes", "pages", "0", "actions"], run_item)), "unknownAction");
        // Round 17 (D429): a command instead of an action; one of the two, its own, on a run item.
        let cmd_of = |v: Value| with(good(), &["contributes", "pages", "0", "actions"], v);
        let own_cmd = good()["contributes"]["commands"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(reason(cmd_of(json!([{ "id": "go", "role": "run", "label": "a", "command": own_cmd }]))), "ok");
        assert_eq!(reason(cmd_of(json!([{ "id": "go", "role": "run", "label": "a", "command": "nope" }]))), "unknownCommand");
        let both = json!([{ "id": "go", "role": "run", "label": "a", "command": own_cmd, "action": "run" }]);
        assert_eq!(reason(cmd_of(both)), "actionAndCommand");
        assert_eq!(reason(cmd_of(json!([{ "id": "go", "role": "save", "label": "a", "command": own_cmd }]))), "actionAndCommand");
        // Round 17 (D436): `ignoreRequired` is an optional boolean.
        let ign = |v: Value| cmd_of(json!([{ "id": "go", "role": "run", "label": "a", "command": own_cmd, "ignoreRequired": v }]));
        assert_eq!(reason(ign(json!(true))), "ok");
        assert_eq!(reason(ign(json!(false))), "ok");
        assert_eq!(reason(ign(json!("yes"))), "schema");
        assert_eq!(reason(ign(json!(1))), "schema");
        let act = |o: Value| with(good(), &["contributes", "actions"], json!([o]));
        assert_eq!(reason(act(json!({ "id": "run", "label": "a", "output": "table", "kinds": ["nope"] }))), "unknownKind");
        assert_eq!(reason(act(json!({ "id": "run", "label": "a", "output": "chart" }))), "schema");
        assert_eq!(reason(act(json!({ "id": "run", "label": "a", "output": "table", "extra": 1 }))), "schema");
        assert_eq!(reason(act(json!({ "id": "run", "label": "a", "output": "table", "kinds": ["item"], "confirm": "k" }))), "ok");
        let tabs = json!([{ "id": "r", "type": "output", "label": "t" }, { "id": "r", "type": "view", "label": "t" }]);
        assert_eq!(reason(with(good(), &["contributes", "pages", "0", "resultTabs"], tabs)), "duplicate");
        assert_eq!(reason(with(good(), &["contributes", "pages", "0", "resultTabs"], json!([{ "id": "r", "type": "chart", "label": "t" }]))), "schema");
        let set = |o: Value| with(good(), &["contributes", "settings"], json!([o]));
        assert_eq!(reason(set(json!({ "name": "n", "label": "l", "type": "number", "default": "x" }))), "badSetting");
        assert_eq!(reason(set(json!({ "name": "n", "label": "l", "type": "boolean", "default": "yes" }))), "badSetting");
        assert_eq!(reason(set(json!({ "name": "n", "label": "l", "type": "enum", "default": "a" }))), "badSetting");
        assert_eq!(reason(set(json!({ "name": "n", "label": "l", "type": "enum", "default": "b", "options": [{ "value": "a", "label": "x" }] }))), "badSetting");
        assert_eq!(reason(set(json!({ "name": "n", "label": "l", "type": "text", "default": "", "options": [] }))), "badSetting");
        assert_eq!(reason(set(json!({ "name": "n", "label": "l", "type": "color", "default": "" }))), "schema");
        assert_eq!(reason(with(good(), &["contributes", "settings"], json!([{ "name": "n", "label": "l", "type": "text", "default": "" }, { "name": "n", "label": "l", "type": "text", "default": "" }]))), "duplicate");
        assert_eq!(reason(with(good(), &["author"], json!(5))), "schema");
        assert_eq!(reason(with(good(), &["contributes", "commands", "0", "palette"], json!("yes"))), "schema");
        // Round 4.
        assert_eq!(reason(with(good(), &["upgradesFrom"], json!("not a range"))), "badUpgradesFrom");
        assert_eq!(reason(with(good(), &["upgradesFrom"], json!(">=0.1.0"))), "ok");
        assert_eq!(reason(with(good(), &["requires", "network"], json!({ "hosts": ["Bad Host"] }))), "badHost");
        assert_eq!(reason(with(good(), &["requires", "network"], json!({ "hosts": ["a.com:99999"] }))), "badHost");
        assert_eq!(reason(with(good(), &["requires", "network"], json!({ "hosts": ["*.a.com", "b.com:8080"], "other": 1 }))), "schema");
        assert_eq!(reason(with(good(), &["requires", "secrets"], json!({ "names": ["no spaces"] }))), "badSecretName");
        assert_eq!(reason(with(good(), &["requires", "secrets"], json!({ "names": ["ok-name"], "plaintext": true }))), "ok");
        let field = |f: Value| with(good(), &["contributes", "kinds", "0", "fields"], json!({ "url": f }));
        assert_eq!(reason(field(json!({ "type": "text", "grants": "network" }))), "grantsUndeclared");
        assert_eq!(reason(with(field(json!({ "type": "text", "grants": "files" })), &["requires", "network"], json!({ "fromResources": true }))), "badGrants");
        assert_eq!(reason(with(field(json!({ "type": "secret", "grants": "network" })), &["requires", "network"], json!({ "fromResources": true }))), "badGrants");
        assert_eq!(reason(with(field(json!({ "type": "text", "grants": "network" })), &["requires", "network"], json!({ "fromResources": true }))), "ok");
        assert_eq!(reason(field(json!({ "type": "colour" }))), "schema");
        assert_eq!(reason(field(json!({ "type": "text", "secrets": true }))), "ok");
        assert_eq!(reason(field(json!({ "type": "number", "secrets": true }))), "badSecretsField");
        assert_eq!(reason(with(field(json!({ "type": "text", "grants": "network", "secrets": true })), &["requires", "network"], json!({ "fromResources": true }))), "badSecretsField");
        assert_eq!(reason(with(good(), &["contributes", "commands", "0", "palette"], json!(true))), "ok");
        assert_eq!(reason(with(with(good(), &["author"], json!("me")), &["license"], json!("MIT"))), "ok");
    }

    #[test]
    fn round11_languages_each_rejection() {
        let langs = |v: Value| with(good(), &["contributes", "languages"], v);
        let one = |o: Value| langs(json!([o]));
        let ok = json!({ "locale": "zh-CN", "name": "简体中文", "shell": "locales/en-US.json" });
        assert_eq!(reason(one(ok.clone())), "ok");
        assert_eq!(reason(langs(json!([]))), "ok");
        assert_eq!(reason(one(json!({ "locale": "zh-Hant-TW", "name": "x", "shell": "./locales/en-US.json" }))), "ok");
        assert_eq!(reason(one(json!({ "locale": "a".repeat(35), "name": "x", "shell": "locales/en-US.json" }))), "ok");
        for bad in [
            langs(json!({ "locale": "zh-CN" })),
            langs(json!(["zh-CN"])),
            one(json!({ "locale": "zh-CN", "name": "x", "shell": "locales/en-US.json", "extra": 1 })),
            one(json!({ "locale": "zh-CN", "name": "x" })),
            one(json!({ "name": "x", "shell": "locales/en-US.json" })),
            one(json!({ "locale": "zh-CN", "shell": "locales/en-US.json" })),
            one(json!({ "locale": 5, "name": "x", "shell": "locales/en-US.json" })),
            one(json!({ "locale": "zh_CN", "name": "x", "shell": "locales/en-US.json" })),
            one(json!({ "locale": "zh CN", "name": "x", "shell": "locales/en-US.json" })),
            one(json!({ "locale": "-zh", "name": "x", "shell": "locales/en-US.json" })),
            one(json!({ "locale": "zh--CN", "name": "x", "shell": "locales/en-US.json" })),
            one(json!({ "locale": "", "name": "x", "shell": "locales/en-US.json" })),
            one(json!({ "locale": "a".repeat(36), "name": "x", "shell": "locales/en-US.json" })),
            one(json!({ "locale": "zh-CN", "name": " ", "shell": "locales/en-US.json" })),
            one(json!({ "locale": "zh-CN", "name": "x", "shell": "../en-US.json" })),
            one(json!({ "locale": "zh-CN", "name": "x", "shell": "/etc/hosts.json" })),
            one(json!({ "locale": "zh-CN", "name": "x", "shell": "locales/missing.json" })),
            one(json!({ "locale": "zh-CN", "name": "x", "shell": "main.js" })),
            one(json!({ "locale": "zh-CN", "name": "x", "shell": "locales" })),
            langs(json!([ok.clone(), ok.clone()])),
            langs(json!([ok.clone(), { "locale": "ZH-cn", "name": "y", "shell": "locales/en-US.json" }])),
        ] {
            assert_eq!(reason(bad.clone()), "badLanguages", "{bad}");
        }
    }

    #[test]
    fn round11_language_file_through_a_link_out_of_the_package_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let m = with(good(), &["contributes", "languages"], json!([{ "locale": "zh-CN", "name": "x", "shell": "shell/zh.json" }]));
        let dir = write(tmp.path(), "test.alpha", "0.1.0", &m);
        let outside = tmp.path().join("outside.json");
        std::fs::write(&outside, "{}").unwrap();
        std::fs::create_dir_all(dir.join("shell")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("shell/zh.json")).unwrap();
        assert_eq!(load_package(&dir).unwrap_err().reason, "badLanguages");
    }

    #[test]
    fn round11_startup_pages() {
        let pages = |v: Value| with(good(), &["contributes", "pages"], v);
        let solo = json!({ "id": "home", "startup": true });
        assert_eq!(reason(pages(json!([{ "id": "editor" }, solo.clone()]))), "ok");
        assert_eq!(reason(pages(json!([{ "id": "editor" }, solo.clone(), { "id": "two", "startup": true }]))), "badStartup", "two startup pages");
        assert_eq!(reason(pages(json!([{ "id": "editor", "startup": true }]))), "badStartup", "a kind's page");
        let tree_page = with(pages(json!([{ "id": "editor" }, solo.clone()])), &["contributes", "trees", "0", "page"], json!("home"));
        assert_eq!(reason(tree_page), "badStartup", "a tree's page");
        assert_eq!(reason(pages(json!([{ "id": "editor", "startup": "yes" }]))), "schema");
        let p = {
            let tmp = tempfile::tempdir().unwrap();
            let dir = write(tmp.path(), "test.alpha", "0.1.0", &pages(json!([{ "id": "editor" }, solo])));
            load_package(&dir).unwrap()
        };
        assert!(p.page("home").unwrap().startup && !p.page("editor").unwrap().startup);

        // Round 13 (D403): `legacyKinds` is no longer a manifest field.
        assert_eq!(reason(with(good(), &["legacyKinds"], json!(["note"]))), "schema");
    }

    #[test]
    fn d466_pages_use_an_environment_unless_they_say_not() {
        let pages = |v: Value| with(good(), &["contributes", "pages"], v);
        let tmp = tempfile::tempdir().unwrap();
        let dir = write(tmp.path(), "test.alpha", "0.1.0", &pages(json!([{ "id": "editor" }, { "id": "home", "startup": true, "usesEnv": false }])));
        let p = load_package(&dir).unwrap();
        assert!(p.page("editor").unwrap().uses_env, "the default");
        assert!(!p.page("home").unwrap().uses_env, "an explicit exception");
    }

    #[test]
    fn program_and_event_declarations_and_their_rejections() {
        let progs = |v: Value| with(good(), &["requires", "programs"], v);
        assert_eq!(reason(progs(json!([{ "name": "echo", "source": "system" }]))), "ok");
        assert_eq!(reason(progs(json!([{ "name": "x", "source": "system", "searchPaths": ["/Library/X/*/bin", "/opt/x/bin", "/opt/h/opt/pg@*/bin"] }]))), "ok");
        assert_eq!(reason(progs(json!([{ "name": "x", "source": "system", "searchPaths": "/opt/x/bin" }]))), "schema");
        assert_eq!(reason(progs(json!([{ "name": "x", "source": "plugin", "path": "bin/x.sh" }]))), "ok", "a missing file is reported at run time");
        for bad in [
            json!([{ "name": "echo", "source": "system", "path": "bin/echo" }]),
            json!([{ "name": "x", "source": "plugin" }]),
            json!([{ "name": "x", "source": "plugin", "path": "../x" }]),
            json!([{ "name": "x", "source": "plugin", "path": "/bin/echo" }]),
            json!([{ "name": "x", "source": "plugin", "path": "" }]),
            json!([{ "name": "x", "source": "elsewhere" }]),
            json!([{ "name": "a b", "source": "system" }]),
            json!([{ "name": "a/b", "source": "system" }]),
            json!([{ "name": "", "source": "system" }]),
            json!([{ "name": "x".repeat(65), "source": "system" }]),
            json!([{ "name": "echo", "source": "system" }, { "name": "echo", "source": "system" }]),
            // Round 15: searchPaths only for system programs, absolute, one whole `*` component.
            json!([{ "name": "x", "source": "plugin", "path": "bin/x.sh", "searchPaths": ["/opt/x/bin"] }]),
            json!([{ "name": "x", "source": "system", "searchPaths": ["opt/x/bin"] }]),
            json!([{ "name": "x", "source": "system", "searchPaths": ["/opt/../bin"] }]),
            json!([{ "name": "x", "source": "system", "searchPaths": ["/opt/*/*/bin"] }]),
            json!([{ "name": "x", "source": "system", "searchPaths": ["/opt/x**/bin"] }]),
            json!([{ "name": "x", "source": "system", "searchPaths": vec!["/a"; 9] }]),
        ] {
            assert_eq!(reason(progs(bad.clone())), "badPrograms", "{bad}");
        }
        // A link that leads out of the package.
        let tmp = tempfile::tempdir().unwrap();
        let dir = write(tmp.path(), "test.alpha", "0.1.0", &progs(json!([{ "name": "x", "source": "plugin", "path": "bin/x" }])));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::os::unix::fs::symlink("/bin/echo", dir.join("bin/x")).unwrap();
        assert_eq!(load_package(&dir).unwrap_err().reason, "badPrograms");

        let evs = |v: Value| with(good(), &["contributes", "events"], v);
        assert_eq!(reason(evs(json!(["resource.changed", "run.ended"]))), "ok");
        assert_eq!(reason(evs(json!(["resource.saved"]))), "badEvents");
        assert_eq!(reason(evs(json!(["run.ended", "run.ended"]))), "badEvents");

        // The program list is part of the permissions and of their fingerprint (D331).
        let tmp = tempfile::tempdir().unwrap();
        let one = load_package(&write(tmp.path(), "test.alpha", "0.1.0", &progs(json!([{ "name": "echo", "source": "system" }])))).unwrap();
        let tmp2 = tempfile::tempdir().unwrap();
        let two = load_package(&write(
            tmp2.path(),
            "test.alpha",
            "0.1.0",
            &progs(json!([{ "name": "echo", "source": "system" }, { "name": "hello", "source": "plugin", "path": "bin/hello.sh" }])),
        ))
        .unwrap();
        assert_ne!(perm_fingerprint(&one.permissions()), perm_fingerprint(&two.permissions()));
        let list = two.permission_list(|_| false);
        let programs = list.iter().find(|p| p.id == "programs").unwrap();
        assert_eq!(programs.detail, "echo, hello (plugin)");
    }

    #[test]
    fn reference_field_declarations_and_their_rejections() {
        let field = |f: Value| with(good(), &["contributes", "kinds", "0", "fields"], json!({ "body": f }));
        let net = |m: Value| with(m, &["requires", "network"], json!({ "fromResources": true }));
        for ty in ["text", "longtext", "code"] {
            assert_eq!(reason(field(json!({ "type": ty, "refs": true }))), "ok", "{ty}");
        }
        assert_eq!(reason(field(json!({ "type": "ref" }))), "ok");
        // refs and secrets on one field: two different marks, allowed.
        assert_eq!(reason(field(json!({ "type": "longtext", "refs": true, "secrets": true }))), "ok");
        for ty in ["number", "boolean", "date", "datetime", "enum", "secret", "ref"] {
            assert_eq!(reason(field(json!({ "type": ty, "refs": true }))), "badRefsField", "{ty}");
        }
        assert_eq!(reason(net(field(json!({ "type": "text", "refs": true, "grants": "network" })))), "badRefsField");
        assert_eq!(reason(net(field(json!({ "type": "ref", "grants": "network" })))), "badRefsField");
        assert_eq!(reason(field(json!({ "type": "ref", "secrets": true }))), "badSecretsField");
        assert_eq!(reason(field(json!({ "type": "text", "refs": "yes" }))), "schema");
        // D484 §16: an attachment field takes images and carries no other marks; `accept` belongs to it only.
        assert_eq!(reason(field(json!({ "type": "attachment", "accept": ["image"] }))), "ok");
        for bad in [json!({ "type": "attachment" }), json!({ "type": "attachment", "accept": ["pdf"] }), json!({ "type": "text", "accept": ["image"] }), json!({ "type": "attachment", "accept": ["image"], "secrets": true })] {
            assert_eq!(reason(field(bad.clone())), if bad["secrets"] == json!(true) { "badSecretsField" } else { "badAttachmentField" }, "{bad}");
        }
        assert_eq!(reason(field(json!({ "type": "attachment", "accept": ["image"], "refs": true }))), "badRefsField");
        // The write rules carry the reference fields.
        let tmp = tempfile::tempdir().unwrap();
        let m = with(good(), &["contributes", "kinds", "0", "fields"], json!({ "body": { "type": "longtext", "refs": true }, "to": { "type": "ref" } }));
        write(tmp.path(), "test.alpha", "0.1.0", &m);
        let rules = Registry::scan(tmp.path()).rules();
        let r = &rules["test.alpha:item"];
        assert_eq!((r.text_refs.clone(), r.ref_fields.clone()), (vec!["body".to_string()], vec!["to".to_string()]));
    }

    #[test]
    fn registry_keeps_the_highest_version_and_lists_rejections() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), "test.alpha", "0.1.0", &good());
        write(tmp.path(), "test.alpha", "0.10.0", &with(good(), &["version"], json!("0.10.0")));
        write(tmp.path(), "test.alpha", "0.2.0", &good()); // version mismatch: rejected
        let reg = Registry::scan(tmp.path());
        assert_eq!(reg.plugins().len(), 1);
        assert_eq!(reg.plugins()[0].version, "0.10.0");
        assert_eq!(reg.rejected().len(), 1);
        let rules = reg.rules();
        assert_eq!(rules["test.alpha:item"].tree.as_deref(), Some("resources"));
    }

    /// Round 12 (D389, D390): `requires.resources` is the permission `resourcesAll`; `drop` needs a tree.
    #[test]
    fn round12_requires_resources_and_drop() {
        assert_eq!(reason(with(good(), &["requires", "resources"], json!(true))), "ok");
        assert_eq!(reason(with(good(), &["requires", "resources"], json!(false))), "ok");
        assert_eq!(reason(with(good(), &["requires", "resources"], json!("yes"))), "schema");
        assert_eq!(reason(with(good(), &["requires", "resources"], json!({ "all": true }))), "schema");
        let tmp = tempfile::tempdir().unwrap();
        let plain = write(tmp.path(), "test.alpha", "0.1.0", &good());
        let plain = load_package(&plain).unwrap();
        let tmp2 = tempfile::tempdir().unwrap();
        let all = write(tmp2.path(), "test.alpha", "0.1.0", &with(good(), &["requires", "resources"], json!(true)));
        let all = load_package(&all).unwrap();
        assert!(all.permissions().contains(PERM_RESOURCES_ALL) && !plain.permissions().contains(PERM_RESOURCES_ALL));
        assert!(!all.permissions().contains("resources"));
        // Into the fingerprint, and listed with no detail for the confirmation.
        assert_ne!(perm_fingerprint(&all.permissions()), perm_fingerprint(&plain.permissions()));
        let listed = all.permission_list(|_| false);
        let p = listed.iter().find(|p| p.id == PERM_RESOURCES_ALL).expect("listed");
        assert_eq!((p.detail.as_str(), p.required), ("", true));
        assert!(!plain.permission_list(|_| false).iter().any(|p| p.id == PERM_RESOURCES_ALL));

        let kind = |k: Value| with(good(), &["contributes", "kinds", "0"], k);
        let base = json!({ "id": "item", "label": "kind.item", "icon": "box", "page": "editor" });
        let mut d = base.clone();
        d["drop"] = json!(true);
        assert_eq!(reason(kind(d.clone())), "dropWithoutTree");
        d["tree"] = json!("resources");
        assert_eq!(reason(kind(d.clone())), "ok");
        d["drop"] = json!("yes");
        assert_eq!(reason(kind(d)), "schema");
    }

    #[test]
    fn interface_names() {
        use crate::manifest::valid_interface as v;
        assert!(v("onedesk.ai.chat/1") && v("a/12"));
        for bad in ["", "x", "x/", "/1", "X/1", "a/b", "a b/1", "a/1/2"] {
            assert!(!v(bad), "{bad}");
        }
    }
}
