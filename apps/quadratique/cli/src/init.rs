use std::io::Write;
use std::path::{Path, PathBuf};

use acid_cat_core::{CallFailure, Kind, Outcome};
use quadratique_server::app::input_refusal;
use quadratique_server::catalog::{
    ClaimsHeld, FailureClaimsHeldOrHumanOnlyOrKeyReserved as InitFailure, HumanOnly, KeyReserved,
    WorkspaceInitInput,
};
use quadratique_server::domain::{Binding, Caller};
use quadratique_server::git::{default_branch, environment};
use serde_json::{Map, Value, json};

use crate::agents_line;
use crate::background;
use crate::caller;
use crate::commands::{self, Refusal, refused};
use crate::config::RemoteWorkspace;
use crate::login;
use crate::shipped;

struct SkillFile {
    path: &'static str,
    text: &'static str,
    shipped: &'static [&'static str],
}

const SKILL_FILES: [SkillFile; 1] = [SkillFile {
    path: ".agents/skills/quadratique/SKILL.md",
    text: include_str!("skill/SKILL.md"),
    shipped: shipped::SKILL_MD,
}];
const AGENTS_PATH: &str = "AGENTS.md";
pub const AGENTS_LINE: &str = "We use Quadratique for issues: every task is an issue there. Use the `quadratique` skill (`.agents/skills/quadratique/SKILL.md`) for anything about tasks.";
const COMMIT_MESSAGE: &str = "Use Quadratique for issues";
const LINK_DEPTH: usize = 40;
const KEPT: &str = "different: yours is kept";

/// The texts `init print` gives, by the name an agent passes.
fn printable() -> [(&'static str, String); 2] {
    [
        ("SKILL.md", SKILL_FILES[0].text.to_owned()),
        (AGENTS_PATH, format!("{AGENTS_LINE}\n")),
    ]
}

/// The build's text of one setup file, which the command line writes as it is, so that an agent can merge it with a
/// file a person changed. It needs no repository and no server, and writes nothing.
pub fn text(name: &str) -> Result<String, CallFailure> {
    let texts = printable();
    let known: Vec<&str> = texts.iter().map(|(known, _)| *known).collect();
    texts
        .into_iter()
        .find(|(known, _)| *known == name)
        .map(|(_, text)| text)
        .ok_or_else(|| {
            refused(
                Kind::InvalidInput,
                format!("init print knows {}, not {name:?}.", known.join(", ")),
            )
        })
}

fn file_name(shown: &str) -> &str {
    Path::new(shown)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(shown)
}

/// The warning for a skill file kept because a person changed it: it names the file and the
/// command that prints the build's text to merge into it.
fn kept_warning(shown: &str) -> String {
    format!(
        "{shown} was kept: a person changed it, so it lacks this build's text. Merge that text into it: quadratique init print {}",
        file_name(shown)
    )
}

fn changed_meanwhile(shown: &str) -> String {
    format!("{shown} was kept: it changed while init ran. Run quadratique init again.")
}

fn blocked_warning(shown: &str, reason: &str) -> String {
    format!("{shown} cannot be written: {reason}. init stops there until that is fixed.")
}

fn key_of(folder: &str) -> Option<String> {
    let key: String = folder
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .skip_while(|character| !character.is_ascii_alphabetic())
        .take(10)
        .collect::<String>()
        .to_ascii_uppercase();
    (key.len() >= 2).then_some(key)
}

/// What a setup file holds, in bytes as read.
enum Content {
    Absent,
    Same(Vec<u8>),
    Earlier(Vec<u8>),
    Different(Vec<u8>),
}

impl Content {
    fn bytes(&self) -> Option<&[u8]> {
        match self {
            Content::Absent => None,
            Content::Same(bytes) | Content::Earlier(bytes) | Content::Different(bytes) => {
                Some(bytes)
            }
        }
    }
}

enum Destination {
    Here(Content),
    LinkInside { target: PathBuf, content: Content },
    LinkOutside(PathBuf),
}

fn landing(path: &Path, depth: usize) -> std::io::Result<PathBuf> {
    if depth > LINK_DEPTH {
        return Err(std::io::Error::other(format!(
            "{} goes through more than {LINK_DEPTH} links",
            path.display()
        )));
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let target = std::fs::read_link(path)?;
            let parent = path.parent().unwrap_or(Path::new("/"));
            landing(&parent.join(target), depth + 1)
        }
        Ok(_) => path.canonicalize(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => Ok(landing(parent, depth + 1)?.join(name)),
                _ => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

fn read(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

type Classify<'a> = &'a dyn Fn(Vec<u8>) -> Content;

fn inspect(root: &Path, relative: &str, classify: Classify) -> std::io::Result<Destination> {
    let lexical = root.join(relative);
    let target = landing(&lexical, 0)?;
    if !target.starts_with(root) {
        return Ok(Destination::LinkOutside(target));
    }
    let content = read(&target)?.map_or(Content::Absent, classify);
    Ok(if target == lexical {
        Destination::Here(content)
    } else {
        Destination::LinkInside { target, content }
    })
}

#[cfg(unix)]
fn writable(path: &Path) -> bool {
    rustix::fs::access(path, rustix::fs::Access::WRITE_OK).is_ok()
}

/// Windows has no `access`, and it ignores the read-only attribute on a folder: only a file's attribute is told
/// before trying, and a folder whose access rules refuse the write is found by the write itself.
#[cfg(windows)]
fn writable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_dir() || !metadata.permissions().readonly())
}

/// Why a write of `target` would fail now, when it can be told before trying: the file or the
/// folder that would receive it is not writable.
fn write_blocker(target: &Path) -> Option<String> {
    if std::fs::symlink_metadata(target).is_ok() && !writable(target) {
        return Some(format!("{} is not writable", target.display()));
    }
    let folder = target.ancestors().skip(1).find(|folder| folder.exists())?;
    (!writable(folder)).then(|| format!("{} is not writable", folder.display()))
}

/// What became of a write or a removal that the file's content allowed when init looked.
enum Done {
    Done,
    /// The file no longer held what init read, so it was left as it is now.
    ChangedMeanwhile,
}

struct File {
    shown: &'static str,
    target: PathBuf,
    linked: bool,
    content: Content,
}

impl File {
    fn plan(root: &Path, shown: &'static str, classify: Classify) -> Result<File, String> {
        let destination =
            inspect(root, shown, classify).map_err(|error| format!("{shown}: {error}"))?;
        let reached = match &destination {
            Destination::Here(_) => root.join(shown),
            Destination::LinkInside { target, .. } | Destination::LinkOutside(target) => {
                target.clone()
            }
        };
        if reached.to_str().is_none() {
            return Err(format!(
                "{shown} leads to {}, a path that is not UTF-8 text: quadratique init could not print the commit for it.",
                reached.display()
            ));
        }
        Ok(match destination {
            Destination::Here(content) => File {
                shown,
                target: root.join(shown),
                linked: false,
                content,
            },
            Destination::LinkInside { target, content } => File {
                shown,
                target,
                linked: true,
                content,
            },
            Destination::LinkOutside(target) => {
                return Err(format!(
                    "{shown} is a link to {}, outside this repository: quadratique init writes nothing outside the repository and nothing into an agent's configuration.",
                    target.display()
                ));
            }
        })
    }

    fn committed(&self, root: &Path) -> String {
        relative(&self.target, root)
    }

    fn uncommitted(&self, root: &Path) -> bool {
        uncommitted(root, &self.committed(root))
    }

    fn still_as_read(&self) -> std::io::Result<bool> {
        Ok(read(&self.target)?.as_deref() == self.content.bytes())
    }

    /// Writes `bytes` in the file's place. A new file is created only where none is; a file is
    /// replaced by a new one renamed over it, so another hard link to the old file keeps its
    /// bytes. Either is skipped when the file no longer holds what init read.
    fn write(&self, bytes: &[u8]) -> std::io::Result<Done> {
        let folder = self.target.parent().unwrap_or(Path::new("/"));
        std::fs::create_dir_all(folder)?;
        if matches!(self.content, Content::Absent) {
            let mut file = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&self.target)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    return Ok(Done::ChangedMeanwhile);
                }
                Err(error) => return Err(error),
            };
            file.write_all(bytes)?;
            return Ok(Done::Done);
        }
        if !self.still_as_read()? {
            return Ok(Done::ChangedMeanwhile);
        }
        if !writable(&self.target) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{} is not writable", self.target.display()),
            ));
        }
        let permissions = std::fs::metadata(&self.target)?.permissions();
        let temporary = folder.join(format!(
            ".{}.quadratique-{}",
            file_name(self.shown),
            std::process::id()
        ));
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .and_then(|mut file| file.write_all(bytes))
            .and_then(|()| std::fs::set_permissions(&temporary, permissions))
            .and_then(|()| std::fs::rename(&temporary, &self.target));
        if written.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        written.map(|()| Done::Done)
    }
}

fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn git(root: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    environment::without_trace(&mut command)
        .arg("-C")
        .arg(root)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

fn uncommitted(root: &Path, path: &str) -> bool {
    git(root)
        .args([
            "--literal-pathspecs",
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--",
            path,
        ])
        .output()
        .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
}

pub use quadratique_server::home::shell_word;

fn skill_content(file: &SkillFile) -> impl Fn(Vec<u8>) -> Content {
    |bytes| {
        if bytes == file.text.as_bytes() {
            Content::Same(bytes)
        } else if shipped::is_listed(&bytes, file.shipped) {
            Content::Earlier(bytes)
        } else {
            Content::Different(bytes)
        }
    }
}

fn agents_content(bytes: Vec<u8>) -> Content {
    match agents_line::find(&bytes, AGENTS_LINE) {
        agents_line::Found::Current => Content::Same(bytes),
        agents_line::Found::Absent => Content::Different(bytes),
    }
}

enum ProjectStep {
    Bound(Value),
    Create {
        key: String,
        checked_input: Value,
        from: String,
    },
    /// A dry run found no running server to ask, and starts none.
    NotLookedUp(String),
}

struct Plan {
    root: PathBuf,
    client: Option<caller::Client>,
    remote: Option<(RemoteWorkspace, Caller)>,
    skills: Vec<(File, &'static str)>,
    agents: File,
    project: ProjectStep,
    dry_run: bool,
}

type Connected = (caller::Client, Option<(RemoteWorkspace, Caller)>);

pub async fn init(request: WorkspaceInitInput) -> Result<Value, Refusal<InitFailure>> {
    apply(check(request).await?).await
}

/// The server to ask about projects. A dry run asks only a server that already runs, so that it
/// writes nothing; when there is none it says why.
async fn server(dry_run: bool) -> Result<Result<Connected, String>, CallFailure> {
    if !dry_run {
        return crate::remote_with_target()
            .await
            .map(|(client, target, caller)| {
                let remote = match target {
                    caller::Target::Remote(ws) => Some((ws, caller)),
                    caller::Target::Local(_) => None,
                };
                Ok((client, remote))
            })
            .map_err(|error| error.for_a_command(&crate::route::McpTool::Absent));
    }
    let caller = caller::detect(Binding::Cli)
        .map_err(|error| refused(Kind::InvalidInput, error.to_string()))?;
    if let Some(workspace) =
        match crate::config::resolve_workspace(caller.working_copy.remote.as_deref()) {
            Ok(found) => found,
            Err(error) => return Ok(Err(error.to_string())),
        }
    {
        return Ok(
            caller::client(&caller, &caller::Target::Remote(workspace.clone()))
                .map(|client| (client, Some((workspace, caller)))),
        );
    }
    let home = match commands::existing_home() {
        Ok(Some(home)) => home,
        Ok(None) => {
            return Ok(Err(
                "no Quadratique server runs, and a dry run starts none".to_owned()
            ));
        }
        Err(message) => return Ok(Err(message)),
    };
    let endpoint = match running_server(&home).await {
        Ok(endpoint) => endpoint,
        Err(why) => return Ok(Err(why)),
    };
    Ok(caller::client(&caller, &caller::Target::Local(endpoint)).map(|client| (client, None)))
}

/// The server of this home that answers on its socket with this build's interface, or why a dry run asks none.
#[cfg(unix)]
async fn running_server(home: &background::Home) -> Result<background::Endpoint, String> {
    use background::Observed;

    match background::observe(home)
        .await
        .map_err(|error| error.to_string())?
    {
        Observed::Serving { identity } if background::of_this_build(&identity) => {
            Ok(home.endpoint())
        }
        Observed::Serving { .. } | Observed::Newer(_) => {
            Err("the server that runs is of another build, and a dry run replaces none".to_owned())
        }
        Observed::Free | Observed::Starting { .. } => {
            Err("no Quadratique server runs, and a dry run starts none".to_owned())
        }
        refused => Err(background::refused_to_stop(home, refused)),
    }
}

/// No command reaches a server on Windows yet (QUA-61).
#[cfg(not(unix))]
async fn running_server(_home: &background::Home) -> Result<background::Endpoint, String> {
    Err(background::LifeError::Unsupported.to_string())
}

async fn check(request: WorkspaceInitInput) -> Result<Plan, Refusal<InitFailure>> {
    let dry_run = request.dry_run.unwrap_or_default();
    let dangerously_take_key = request.dangerously_take_key.unwrap_or_default();
    let caller = match caller::detect(Binding::Cli) {
        Ok(caller) => caller,
        Err(error) => return Err(refused(Kind::InvalidInput, error.to_string()).into()),
    };
    if dangerously_take_key && !caller.is_human() {
        return Err(Refusal::Failure(HumanOnly {}.into()));
    }
    let (Some(repository), Some(root)) = (
        caller.working_copy.repository.clone(),
        caller.working_copy.worktree.clone().map(PathBuf::from),
    ) else {
        return Err(refused(
            Kind::InvalidInput,
            "quadratique init runs inside a git repository.",
        )
        .into());
    };
    let root = match root.canonicalize() {
        Ok(root) => root,
        Err(error) => return Err(refused(Kind::Internal, error.to_string()).into()),
    };
    let folder = Path::new(&repository)
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();

    let planned = SKILL_FILES
        .iter()
        .map(|file| {
            File::plan(&root, file.path, &skill_content(file)).map(|planned| (planned, file.text))
        })
        .collect::<Result<Vec<_>, _>>()
        .and_then(|skills| Ok((skills, File::plan(&root, AGENTS_PATH, &agents_content)?)));
    let (skills, agents) = match planned {
        Ok(planned) => planned,
        Err(refusal) => {
            return Err(refused(
                Kind::InvalidInput,
                format!("{refusal} Nothing was changed."),
            )
            .into());
        }
    };
    let targets: Vec<(&str, &Path)> = skills
        .iter()
        .map(|(file, _)| (file.shown, file.target.as_path()))
        .chain([(agents.shown, agents.target.as_path())])
        .collect();
    for (index, (shown, target)) in targets.iter().enumerate() {
        if let Some((other, _)) = targets[..index].iter().find(|(_, other)| other == target) {
            return Err(refused(
                Kind::InvalidInput,
                format!(
                    "{other} and {shown} both lead to {}: quadratique init writes them as separate files. Nothing was changed.",
                    target.display()
                ),
            )
            .into());
        }
    }
    let (client, remote_target) = match server(dry_run).await? {
        Ok(connected) => connected,
        Err(reason) => {
            return Ok(Plan {
                root,
                client: None,
                remote: None,
                skills,
                agents,
                project: ProjectStep::NotLookedUp(reason),
                dry_run,
            });
        }
    };
    let projects = invoke_value(&client, "project.list", &json!({})).await?;
    let remote = caller.working_copy.remote.clone();
    let bound = projects["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|project| {
            project["repository"] == json!(repository)
                || remote
                    .as_deref()
                    .is_some_and(|r| project["remote"] == json!(r))
        })
        .cloned();
    let project = match bound {
        Some(project) => ProjectStep::Bound(project),
        None => {
            let Some(key) = request.key.or_else(|| key_of(&folder)) else {
                return Err(refused(
                    Kind::InvalidInput,
                    format!(
                        "The folder's name {folder:?} gives no project key: give --key ABC. Nothing was changed."
                    ),
                )
                .into());
            };
            let taken = projects["items"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|project| {
                    project["key"] == json!(key)
                        || project["oldKeys"]
                            .as_array()
                            .is_some_and(|keys| keys.iter().any(|old| old == &json!(key)))
                });
            if let Some(owner) = taken {
                let owner_key = owner["key"].as_str().unwrap_or_default().to_owned();
                if !dangerously_take_key {
                    return Err(Refusal::Failure(KeyReserved { project: owner_key }.into()));
                }
                let held = held_claims(&client, &owner_key).await?;
                if !held.is_empty() {
                    return Err(Refusal::Failure(ClaimsHeld { issues: held }.into()));
                }
            }
            let (default_branch, from) = match request.default_branch {
                Some(branch) => (branch, "--default-branch".to_owned()),
                None => match default_branch::named_by(Path::new(&repository)) {
                    Some((branch, source)) => (branch, source.describe().to_owned()),
                    None => (
                        "main".to_owned(),
                        "nothing in the repository names one: give --default-branch".to_owned(),
                    ),
                },
            };
            let name = request.name.unwrap_or_else(|| folder.clone());
            let mut input = json!({ "key": key, "name": name, "defaultBranch": default_branch });
            if dangerously_take_key {
                input["dangerously-take-key"] = json!(true);
            }
            if let Some(refusal) = input_refusal("project.create", &input) {
                return Err(refused(
                    Kind::InvalidInput,
                    format!("The project cannot be created: {refusal}. Nothing was changed."),
                )
                .into());
            }
            ProjectStep::Create {
                key,
                checked_input: input,
                from,
            }
        }
    };
    Ok(Plan {
        root,
        client: Some(client),
        remote: remote_target,
        skills,
        agents,
        project,
        dry_run,
    })
}

#[derive(Default)]
struct Progress {
    done: Vec<String>,
    committed: Vec<String>,
    warnings: Vec<String>,
}

impl Progress {
    fn failed(&self, step: &str, error: String) -> CallFailure {
        let before = if self.done.is_empty() {
            "Nothing was changed".to_owned()
        } else {
            format!("Done before it: {}", self.done.join("; "))
        };
        refused(
            Kind::Internal,
            format!(
                "{step} failed: {error}. {before}. Run quadratique init again once that is fixed: it does only what is left."
            ),
        )
    }
}

async fn apply(plan: Plan) -> Result<Value, Refusal<InitFailure>> {
    let mut progress = Progress::default();
    let skill_words = match write_skills(&plan, &mut progress) {
        Ok(words) => words,
        Err((step, error)) => return Err(progress.failed(&step, error).into()),
    };
    let project = match create_project(&plan, &mut progress).await {
        Ok(project) => project,
        Err(CreateProjectError::Failure(failure)) => return Err(Refusal::Failure(failure)),
        Err(CreateProjectError::Step(step, error)) => {
            return Err(progress.failed(&step, error).into());
        }
    };
    let agents_word = match add_agents_line(&plan, &mut progress) {
        Ok(word) => word,
        Err((step, error)) => return Err(progress.failed(&step, error).into()),
    };

    let mut files: Map<String, Value> = skill_words
        .into_iter()
        .map(|(path, word)| (path.to_owned(), json!(word)))
        .collect();
    files.insert(AGENTS_PATH.into(), json!(agents_word));
    let mut answer = if progress.warnings.is_empty() {
        json!({ "files": files, "project": project })
    } else {
        json!({ "warnings": progress.warnings, "files": files, "project": project })
    };
    if plan.dry_run {
        answer["dryRun"] = json!(true);
    }
    let links: Map<String, Value> = plan
        .skills
        .iter()
        .map(|(file, _)| file)
        .chain([&plan.agents])
        .filter(|file| file.linked)
        .map(|file| (file.shown.to_owned(), json!(file.committed(&plan.root))))
        .collect();
    if !links.is_empty() {
        let field = if plan.dry_run {
            "wouldWriteThroughLinks"
        } else {
            "writtenThroughLinks"
        };
        answer[field] = Value::Object(links);
    }
    if !plan.dry_run && !progress.committed.is_empty() {
        let paths = progress
            .committed
            .iter()
            .map(|path| shell_word(path))
            .collect::<Vec<_>>()
            .join(" ");
        let git = format!(
            "git -C {} --literal-pathspecs",
            shell_word(&plan.root.display().to_string())
        );
        answer["commit"] = json!(format!(
            "{git} add -- {paths} && {git} commit -m \"{COMMIT_MESSAGE}\" -- {paths}"
        ));
    }
    Ok(answer)
}

type StepFailure = (String, String);

/// The word for a change: what was done, or with --dry-run what would be done, or why it would
/// fail.
fn said(
    plan: &Plan,
    target: &Path,
    done: &str,
    would: &str,
    shown: &str,
    progress: &mut Progress,
) -> String {
    if !plan.dry_run {
        return done.to_owned();
    }
    match write_blocker(target) {
        Some(reason) => {
            progress.warnings.push(blocked_warning(shown, &reason));
            format!("would fail: {reason}")
        }
        None => would.to_owned(),
    }
}

fn write_skills(
    plan: &Plan,
    progress: &mut Progress,
) -> Result<Vec<(&'static str, String)>, StepFailure> {
    plan.skills
        .iter()
        .map(|(skill, text)| Ok((skill.shown, write_skill(skill, text, plan, progress)?)))
        .collect()
}

fn write_skill(
    skill: &File,
    text: &str,
    plan: &Plan,
    progress: &mut Progress,
) -> Result<String, StepFailure> {
    let shown = skill.shown;
    let root = &plan.root;
    let (done, would) = match &skill.content {
        Content::Same(_) => {
            if !plan.dry_run && skill.uncommitted(root) {
                progress.committed.push(skill.committed(root));
            }
            return Ok("unchanged".to_owned());
        }
        Content::Different(_) => {
            progress.warnings.push(kept_warning(shown));
            return Ok(KEPT.to_owned());
        }
        Content::Absent => ("created", "would create"),
        Content::Earlier(_) => (
            "updated: it held an earlier Quadratique text",
            "would update: it holds an earlier Quadratique text",
        ),
    };
    if !plan.dry_run {
        let written = skill
            .write(text.as_bytes())
            .map_err(|error| (format!("Writing {shown}"), error.to_string()))?;
        if let Done::ChangedMeanwhile = written {
            progress.warnings.push(changed_meanwhile(shown));
            return Ok(KEPT.to_owned());
        }
        progress.done.push(format!("wrote {shown}"));
        progress.committed.push(skill.committed(root));
    }
    Ok(said(plan, &skill.target, done, would, shown, progress))
}

enum CreateProjectError {
    Failure(InitFailure),
    Step(String, String),
}

async fn invoke_value(
    client: &caller::Client,
    capability: &str,
    input: &Value,
) -> Result<Value, CallFailure> {
    match client.invoke(capability, input).await {
        Outcome::Value(value) => Ok(value),
        Outcome::Failure(failure) => Err(refused(
            Kind::Internal,
            format!("{capability} failed: {failure}"),
        )),
        Outcome::CallFailure(failure) => Err(failure),
    }
}

async fn held_claims(client: &caller::Client, project: &str) -> Result<Vec<String>, CallFailure> {
    let mut issues = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut input = json!({
            "where": [{ "field": "project", "op": "=", "values": [project] }],
            "claim": "any",
        });
        if let Some(token) = cursor.take() {
            input["cursor"] = json!(token);
        }
        let answer = invoke_value(client, "issue.list", &input).await?;
        issues.extend(
            answer["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|issue| issue["id"].as_str().map(str::to_owned)),
        );
        cursor = answer
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if cursor.is_none() {
            return Ok(issues);
        }
    }
}

async fn create_project(plan: &Plan, progress: &mut Progress) -> Result<Value, CreateProjectError> {
    let failed =
        |message: String| CreateProjectError::Step("Creating the project".to_owned(), message);
    match (&plan.project, &plan.client) {
        (ProjectStep::NotLookedUp(reason), _) => Ok(json!({
            "lookedUp": false,
            "reason": reason,
        })),
        (ProjectStep::Bound(project), _) => Ok(json!({
            "key": project["key"],
            "created": false,
            "defaultBranch": project["defaultBranch"],
        })),
        (
            ProjectStep::Create {
                key,
                checked_input,
                from,
            },
            _,
        ) if plan.dry_run => Ok(json!({
            "key": key,
            "created": false,
            "wouldCreate": true,
            "defaultBranch": checked_input["defaultBranch"],
            "defaultBranchFrom": from,
        })),
        (ProjectStep::Create { .. }, None) => Err(failed("no server to ask".to_owned())),
        (
            ProjectStep::Create {
                key,
                checked_input,
                from,
            },
            Some(client),
        ) => match client.invoke("project.create", checked_input).await {
            Outcome::Value(value) => {
                progress.done.push(format!("created the project {key}"));
                if let Some((ws, caller)) = &plan.remote
                    && let Err(msg) = login::refresh_remote_cache(caller, ws).await
                {
                    progress.warnings.push(format!(
                        "failed to refresh cached remotes for {}: {msg}",
                        ws.url
                    ));
                }
                let mut project = json!({
                    "key": value["key"],
                    "created": true,
                    "defaultBranch": value["defaultBranch"],
                    "defaultBranchFrom": from,
                });
                if let Some(taken_from) = value.get("takenFrom").filter(|value| !value.is_null()) {
                    project["takenFrom"] = taken_from.clone();
                }
                Ok(project)
            }
            Outcome::Failure(failure) => {
                if let Ok(typed) = serde_json::from_value::<InitFailure>(failure.clone()) {
                    return Err(CreateProjectError::Failure(typed));
                }
                Err(failed(serde_json::to_string(&failure).unwrap_or_default()))
            }
            Outcome::CallFailure(failure) => Err(failed(failure.message)),
        },
    }
}

fn add_agents_line(plan: &Plan, progress: &mut Progress) -> Result<String, StepFailure> {
    let agents = &plan.agents;
    let (bytes, done, would) = match &agents.content {
        Content::Same(_) => {
            if !plan.dry_run && agents.uncommitted(&plan.root) {
                progress.committed.push(agents.committed(&plan.root));
            }
            return Ok("unchanged".to_owned());
        }
        // No build wrote an earlier line, so `agents_content` never gives `Earlier`.
        Content::Different(bytes) | Content::Earlier(bytes) => (
            agents_line::updated(bytes, AGENTS_LINE),
            "changed",
            "would change",
        ),
        Content::Absent => (
            agents_line::updated(b"", AGENTS_LINE),
            "created",
            "would create",
        ),
    };
    if !plan.dry_run {
        let written = agents
            .write(&bytes)
            .map_err(|error| (format!("Writing {AGENTS_PATH}"), error.to_string()))?;
        if let Done::ChangedMeanwhile = written {
            progress.warnings.push(changed_meanwhile(AGENTS_PATH));
            return Ok("not written: it changed while init ran".to_owned());
        }
        progress.committed.push(agents.committed(&plan.root));
    }
    Ok(said(
        plan,
        &agents.target,
        done,
        would,
        AGENTS_PATH,
        progress,
    ))
}

/// A repository's setup as `init --dry-run` classifies it, read without writing: whether `init`
/// would bring it to this build's text, the warnings for the files it would keep, and the files
/// it could not read.
#[derive(Default)]
pub struct Setup {
    /// It holds a skill file of Quadratique.
    pub present: bool,
    /// `init` would write a file: one holds an earlier build's text, or one of the
    /// skill files is missing beside another.
    pub older: bool,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

pub fn setup_of(root: &Path) -> Result<Setup, String> {
    let root = root
        .canonicalize()
        .map_err(|error| format!("{}: {error}", root.display()))?;
    let mut setup = Setup::default();
    let mut missing = false;
    for file in &SKILL_FILES {
        match File::plan(&root, file.path, &skill_content(file)).map(|planned| planned.content) {
            Ok(Content::Absent) => missing = true,
            Ok(Content::Same(_)) => setup.present = true,
            Ok(Content::Earlier(_)) => {
                setup.present = true;
                setup.older = true;
            }
            Ok(Content::Different(_)) => {
                setup.present = true;
                setup.warnings.push(kept_warning(file.path));
            }
            Err(problem) => setup.errors.push(problem),
        }
    }
    if setup.present && missing {
        setup.older = true;
    }
    if let Err(problem) = File::plan(&root, AGENTS_PATH, &agents_content) {
        setup.errors.push(problem);
    }
    Ok(setup)
}

#[cfg(test)]
mod tests {
    use super::{Content, Done, File, key_of};

    fn file(target: std::path::PathBuf, content: Content) -> File {
        File {
            shown: "SKILL.md",
            target,
            linked: false,
            content,
        }
    }

    #[test]
    fn a_file_that_changed_after_init_read_it_is_not_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("SKILL.md");
        std::fs::write(&target, "older text\n").unwrap();
        let planned = file(target.clone(), Content::Earlier(b"older text\n".to_vec()));
        std::fs::write(&target, "older text\nand a person's line\n").unwrap();

        assert!(matches!(
            planned.write(b"new text\n").unwrap(),
            Done::ChangedMeanwhile
        ));
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "older text\nand a person's line\n"
        );
    }

    #[test]
    fn a_file_created_after_init_found_none_is_not_overwritten() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("SKILL.md");
        let planned = file(target.clone(), Content::Absent);
        std::fs::write(&target, "a person's file\n").unwrap();

        assert!(matches!(
            planned.write(b"new text\n").unwrap(),
            Done::ChangedMeanwhile
        ));
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "a person's file\n"
        );
    }

    #[test]
    fn a_folder_name_gives_its_letters_and_digits_in_upper_case_from_the_first_letter() {
        assert_eq!(key_of("tally").as_deref(), Some("TALLY"));
        assert_eq!(key_of("2-my_repo.rs").as_deref(), Some("MYREPORS"));
        assert_eq!(key_of("quadratique-tracker").as_deref(), Some("QUADRATIQU"));
        assert_eq!(key_of("x"), None);
        assert_eq!(key_of("--"), None);
    }

    /// Windows ignores the read-only attribute on a folder, so it blocks nothing; on a file it does.
    #[cfg(windows)]
    #[test]
    fn on_windows_only_a_files_read_only_attribute_blocks_a_write() {
        use super::write_blocker;

        let folder = tempfile::tempdir().unwrap();
        let read_only = |path: &std::path::Path, value: bool| {
            let mut permissions = std::fs::metadata(path).unwrap().permissions();
            permissions.set_readonly(value);
            std::fs::set_permissions(path, permissions).unwrap();
        };
        let file = folder.path().join("SKILL.md");
        std::fs::write(&file, "text\n").unwrap();
        read_only(folder.path(), true);
        read_only(&file, true);

        let new_file = write_blocker(&folder.path().join("planning.md"));
        let existing = write_blocker(&file);
        std::fs::write(folder.path().join("planning.md"), "written\n")
            .expect("Windows writes into a folder with the read-only attribute");

        read_only(&file, false);
        read_only(folder.path(), false);
        assert_eq!(new_file, None);
        assert!(existing.is_some_and(|reason| reason.contains("SKILL.md")));
    }
}
