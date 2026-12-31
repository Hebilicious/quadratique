#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Actor {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(rename = "hostThread")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_thread: Option<String>,
    pub kind: ActorKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub name: ActorName,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<ActorName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub principal: Option<Principal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ActorKind {
    #[serde(rename = "human")]
    Human,
    #[serde(rename = "agent")]
    Agent,
}

pub type ActorName = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AdminOnly {}

pub type AsOf = serde_json::Value;

pub type Assignee = serde_json::Value;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AuthSession {
    #[serde(rename = "createdAt")]
    pub created_at: Time,
    pub current: bool,
    #[serde(rename = "expiresAt")]
    pub expires_at: Time,
    pub id: SessionId,
    #[serde(rename = "lastSeenAt")]
    pub last_seen_at: Time,
    #[serde(rename = "userAgent")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BadCursor {}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BaseNotMerged {
    pub bases: Vec<IssueId>,
    pub issue: IssueId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Category {
    #[serde(rename = "backlog")]
    Backlog,
    #[serde(rename = "unstarted")]
    Unstarted,
    #[serde(rename = "started")]
    Started,
    #[serde(rename = "completed")]
    Completed,
    #[serde(rename = "canceled")]
    Canceled,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Change {
    pub at: String,
    pub author: Actor,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub commit: CommitHash,
    pub fields: Vec<FieldChange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<IssueId>,
    pub operation: String,
    pub project: ProjectKey,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChangedIssue {
    pub fields: Vec<String>,
    pub issue: IssueSummary,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Claim {
    pub branch: String,
    pub holder: Actor,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    pub since: String,
    pub worktree: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ClaimsHeld {
    pub issues: Vec<IssueId>,
}

pub type CommitHash = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Cycle {
    pub path: Vec<IssueId>,
}

pub type Date = String;

pub type Extra = serde_json::Value;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FieldChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    pub field: String,
}

pub type GitCommit = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Held {
    pub claim: Claim,
    pub issue: IssueId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HumanOnly {}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImportedIssue {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Assignee>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub key: SourceKey,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<Label>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<Link>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<ImportedRelation>>,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImportedRelation {
    pub key: SourceKey,
    pub kind: ImportedRelationKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ImportedRelationKind {
    #[serde(rename = "blocks")]
    Blocks,
    #[serde(rename = "related")]
    Related,
    #[serde(rename = "duplicate")]
    Duplicate,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct InvalidRemote {
    pub remote: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Issue {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Assignee>,
    #[serde(rename = "blockedBy")]
    pub blocked_by: Vec<IssueId>,
    pub category: Category,
    pub children: Vec<IssueId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim: Option<Claim>,
    #[serde(rename = "createdAt")]
    pub created_at: String,
    #[serde(rename = "createdBy")]
    pub created_by: Actor,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due: Option<Date>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    pub id: IssueId,
    pub labels: Vec<Label>,
    pub links: Vec<Link>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    #[serde(rename = "notReady")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_ready: Option<Vec<NotReadyReason>>,
    pub notes: Vec<Note>,
    pub order: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<IssueId>,
    pub priority: Priority,
    pub project: ProjectKey,
    pub ready: bool,
    pub relations: Vec<Relation>,
    pub revision: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    pub status: Status,
    pub title: String,
    #[serde(rename = "updatedAt")]
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<Work>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueAnswer {
    pub issue: Issue,
    #[serde(rename = "leftForHuman")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_for_human: Option<serde_json::Value>,
}

pub type IssueId = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueIds {
    pub count: i64,
    pub issues: Vec<IssueId>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Assignee>,
    #[serde(rename = "blockedBy")]
    pub blocked_by: Vec<IssueId>,
    pub category: Category,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim: Option<Claim>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due: Option<Date>,
    pub id: IssueId,
    pub labels: Vec<Label>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    #[serde(rename = "notReady")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_ready: Option<Vec<NotReadyReason>>,
    pub order: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<IssueId>,
    pub priority: Priority,
    pub project: ProjectKey,
    pub ready: bool,
    pub revision: i64,
    pub status: Status,
    pub title: String,
    #[serde(rename = "updatedAt")]
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueSummaryAnswer {
    pub issue: IssueSummary,
    #[serde(rename = "leftForHuman")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_for_human: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KeyReserved {
    pub project: ProjectKey,
}

pub type Label = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LandedCommit {
    pub commit: GitCommit,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Link {
    pub id: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MergedBeforeBase {
    pub issues: Vec<IssueId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Move {
    #[serde(rename = "claim")]
    Claim,
    #[serde(rename = "review")]
    Review,
    #[serde(rename = "merge")]
    Merge,
    #[serde(rename = "release")]
    Release,
    #[serde(rename = "checks")]
    Checks,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NameTaken {
    pub view: SavedViewId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NoProject {}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NoWorkingCopy {}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotClaimed {
    pub issue: IssueId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotFound {
    pub id: String,
    pub kind: NotFoundKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NotFoundKind {
    #[serde(rename = "issue")]
    Issue,
    #[serde(rename = "project")]
    Project,
    #[serde(rename = "view")]
    View,
    #[serde(rename = "session")]
    Session,
    #[serde(rename = "notification")]
    Notification,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NotReadyReason {
    #[serde(rename = "category")]
    Category,
    #[serde(rename = "blocked")]
    Blocked,
    #[serde(rename = "children")]
    Children,
    #[serde(rename = "stacked")]
    Stacked,
    #[serde(rename = "assigned")]
    Assigned,
    #[serde(rename = "claimed")]
    Claimed,
    #[serde(rename = "mine")]
    Mine,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Note {
    pub at: String,
    pub author: ActorName,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NotificationEvent {
    #[serde(rename = "human_assigned")]
    HumanAssigned,
    #[serde(rename = "decision_needed")]
    DecisionNeeded,
    #[serde(rename = "review_requested")]
    ReviewRequested,
    #[serde(rename = "checks_failed")]
    ChecksFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NotificationFormat {
    #[serde(rename = "json")]
    Json,
    #[serde(rename = "discord")]
    Discord,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotificationSink {
    #[serde(rename = "createdAt")]
    pub created_at: Time,
    #[serde(rename = "createdBy")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<ActorName>,
    pub enabled: bool,
    pub events: Vec<NotificationEvent>,
    pub format: NotificationFormat,
    #[serde(rename = "hasSecret")]
    pub has_secret: bool,
    pub id: NotificationSinkId,
    pub name: NotificationSinkName,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
    #[serde(rename = "updatedAt")]
    pub updated_at: Time,
    #[serde(rename = "updatedBy")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<ActorName>,
    #[serde(rename = "urlHost")]
    pub url_host: String,
}

pub type NotificationSinkId = String;

pub type NotificationSinkName = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Principal {
    pub id: String,
    pub kind: PrincipalKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PrincipalKind {
    #[serde(rename = "user")]
    User,
    #[serde(rename = "token")]
    Token,
}

pub type Priority = i64;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Project {
    #[serde(rename = "defaultBranch")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Extra>,
    pub key: ProjectKey,
    pub name: String,
    #[serde(rename = "oldKeys")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_keys: Option<Vec<ProjectKey>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteUrl>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub workflow: Workflow,
}

pub type ProjectKey = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectWriteResult {
    #[serde(rename = "defaultBranch")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Extra>,
    pub key: ProjectKey,
    pub name: String,
    #[serde(rename = "oldKeys")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_keys: Option<Vec<ProjectKey>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteUrl>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(rename = "takenFrom")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken_from: Option<ProjectKey>,
    pub workflow: Workflow,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Relation {
    pub category: Category,
    pub direction: RelationDirection,
    pub issue: IssueId,
    pub kind: RelationKind,
    pub status: Status,
    pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RelationDirection {
    #[serde(rename = "outgoing")]
    Outgoing,
    #[serde(rename = "incoming")]
    Incoming,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RelationKind {
    #[serde(rename = "blocks")]
    Blocks,
    #[serde(rename = "related")]
    Related,
    #[serde(rename = "duplicate")]
    Duplicate,
    #[serde(rename = "discovered-from")]
    DiscoveredFrom,
    #[serde(rename = "stacked-on")]
    StackedOn,
}

pub type RemoteUrl = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RepositoryBound {
    pub project: ProjectKey,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Resolved {
    pub issue: IssueId,
    pub status: Status,
}

pub type Role = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedView {
    pub filter: SavedViewFilter,
    pub id: SavedViewId,
    pub name: SavedViewName,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
}

pub type SavedViewFilter = String;

pub type SavedViewId = String;

pub type SavedViewName = String;

pub type SavedViewRevision = i64;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SavedViews {
    pub items: Vec<SavedView>,
    pub revision: SavedViewRevision,
}

pub type SessionId = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Source {
    pub key: String,
    pub name: String,
}

pub type SourceKey = String;

pub type SourceName = String;

pub type Status = String;

pub type Time = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TooManyViews {
    pub most: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UnknownCommit {
    pub commit: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct UnknownStatus {
    pub status: Status,
    pub statuses: Vec<Status>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Work {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub commits: Vec<LandedCommit>,
    #[serde(rename = "pullRequest")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Workflow {
    pub moves: WorkflowMoves,
    pub statuses: Vec<WorkflowStatus>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkflowMoves {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<Status>,
    pub claim: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge: Option<Status>,
    pub release: Status,
    pub review: Status,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkflowStatus {
    pub category: Category,
    pub key: Status,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AuthLoginInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(rename = "no-open")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_open: Option<bool>,
    #[serde(rename = "token-file")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_file: Option<String>,
    pub url: String,
}

pub type AuthLoginOutput = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HistoryQueryInput {
    #[serde(rename = "asOf")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_of: Option<AsOf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<IssueId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HistoryQueryOutput {
    pub items: Vec<Change>,
    #[serde(rename = "nextCursor")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueAdvanceInput {
    pub commit: GitCommit,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub status: Status,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueAdvanceOutput {
    pub left: IssueIds,
    pub moved: IssueIds,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueClaimInput {
    pub issue: IssueId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueCreateInput {
    pub acceptance: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Assignee>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "discoveredFrom")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovered_from: Option<IssueId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due: Option<Date>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<Label>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<IssueId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
    #[serde(rename = "stackedOn")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stacked_on: Option<IssueId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueCreateOutput {
    pub created: bool,
    pub issue: IssueSummary,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueFinishInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<IssueFinishInputConfidence>,
    pub evidence: String,
    #[serde(rename = "humanWords")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub human_words: Option<String>,
    pub issue: IssueId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum IssueFinishInputConfidence {
    #[serde(rename = "high")]
    High,
    #[serde(rename = "medium")]
    Medium,
    #[serde(rename = "low")]
    Low,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueGetInput {
    #[serde(rename = "asOf")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_of: Option<AsOf>,
    pub issue: IssueId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueImportInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
    pub issues: Vec<ImportedIssue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
    pub source: SourceName,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueImportOutput {
    pub created: IssueIds,
    pub finished: IssueIds,
    pub left: IssueIds,
    pub reopened: IssueIds,
    pub updated: IssueIds,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueLinkInput {
    pub issue: IssueId,
    pub kind: RelationKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove: Option<bool>,
    pub target: IssueId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueLinkOutput {
    pub issue: IssueSummary,
    pub relations: Vec<Relation>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueListInput {
    #[serde(rename = "asOf")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_of: Option<AsOf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Assignee>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim: Option<IssueListInputClaim>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#where: Option<Vec<IssueListInputWhereItem>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum IssueListInputClaim {
    #[serde(rename = "mine")]
    Mine,
    #[serde(rename = "any")]
    Any,
    #[serde(rename = "none")]
    None,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "field")]
pub enum IssueListInputWhereItem {
    #[serde(rename = "category")]
    Category {
        op: acid_cat_core::FilterOp,
        values: Vec<Category>,
    },
    #[serde(rename = "id")]
    Id {
        op: acid_cat_core::FilterOp,
        values: Vec<IssueId>,
    },
    #[serde(rename = "labels")]
    Labels {
        op: acid_cat_core::FilterOp,
        values: Vec<Label>,
    },
    #[serde(rename = "order")]
    Order {
        op: acid_cat_core::FilterOp,
        values: Vec<f64>,
    },
    #[serde(rename = "parent")]
    Parent {
        op: acid_cat_core::FilterOp,
        values: Vec<IssueId>,
    },
    #[serde(rename = "priority")]
    Priority {
        op: acid_cat_core::FilterOp,
        values: Vec<Priority>,
    },
    #[serde(rename = "project")]
    Project {
        op: acid_cat_core::FilterOp,
        values: Vec<ProjectKey>,
    },
    #[serde(rename = "revision")]
    Revision {
        op: acid_cat_core::FilterOp,
        values: Vec<i64>,
    },
    #[serde(rename = "status")]
    Status {
        op: acid_cat_core::FilterOp,
        values: Vec<Status>,
    },
    #[serde(rename = "title")]
    Title {
        op: acid_cat_core::FilterOp,
        values: Vec<String>,
    },
    #[serde(rename = "updatedAt")]
    UpdatedAt {
        op: acid_cat_core::FilterOp,
        values: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueListOutput {
    pub items: Vec<IssueSummary>,
    #[serde(rename = "nextCursor")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueReadyInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<Label>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueReadyOutput {
    pub items: Vec<IssueSummary>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueReleaseInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<IssueReleaseInputConfidence>,
    #[serde(rename = "humanWords")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub human_words: Option<String>,
    pub issue: IssueId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum IssueReleaseInputConfidence {
    #[serde(rename = "high")]
    High,
    #[serde(rename = "medium")]
    Medium,
    #[serde(rename = "low")]
    Low,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueUpdateInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Assignee>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear: Option<Vec<IssueUpdateInputClearItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<IssueUpdateInputConfidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due: Option<Date>,
    #[serde(rename = "humanWords")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub human_words: Option<String>,
    pub issue: IssueId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<Label>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<IssueId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub revision: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum IssueUpdateInputClearItem {
    #[serde(rename = "parent")]
    Parent,
    #[serde(rename = "assignee")]
    Assignee,
    #[serde(rename = "milestone")]
    Milestone,
    #[serde(rename = "due")]
    Due,
    #[serde(rename = "description")]
    Description,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum IssueUpdateInputConfidence {
    #[serde(rename = "high")]
    High,
    #[serde(rename = "medium")]
    Medium,
    #[serde(rename = "low")]
    Low,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssuesFinishInput {
    pub evidence: String,
    pub issue: Vec<IssueId>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssuesFinishOutput {
    pub items: Vec<IssueSummary>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotificationCreateInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<NotificationEvent>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<NotificationFormat>,
    pub name: NotificationSinkName,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotificationDeleteInput {
    pub id: NotificationSinkId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotificationDeleteOutput {
    pub deleted: bool,
    pub id: NotificationSinkId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotificationListOutput {
    pub items: Vec<NotificationSink>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotificationTestInput {
    pub id: NotificationSinkId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotificationTestOutput {
    pub delivered: bool,
    pub id: NotificationSinkId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NotificationUpdateInput {
    #[serde(rename = "clearProject")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear_project: Option<bool>,
    #[serde(rename = "clearSecret")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clear_secret: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<NotificationEvent>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<NotificationFormat>,
    pub id: NotificationSinkId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<NotificationSinkName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProgramUpgradeInput {
    #[serde(rename = "allow-downgrade")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_downgrade: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills: Option<bool>,
}

pub type ProgramUpgradeOutput = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectCreateInput {
    #[serde(rename = "dangerously-take-key")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dangerously_take_key: Option<bool>,
    #[serde(rename = "defaultBranch")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Extra>,
    pub key: ProjectKey,
    pub name: String,
    #[serde(rename = "noRemote")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_remote: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectListOutput {
    pub items: Vec<Project>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectRebindInput {
    pub project: ProjectKey,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectRenameInput {
    #[serde(rename = "dangerously-take-key")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dangerously_take_key: Option<bool>,
    pub key: ProjectKey,
    pub project: ProjectKey,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectUpdateInput {
    #[serde(rename = "bindRepository")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bind_repository: Option<bool>,
    #[serde(rename = "defaultBranch")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra: Option<Extra>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(rename = "preserveBoundSince")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preserve_bound_since: Option<bool>,
    pub project: ProjectKey,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<Workflow>,
}

pub type ServerPairOutput = serde_json::Map<String, serde_json::Value>;

pub type ServerSignOutOutput = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ServerStartInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui: Option<i64>,
}

pub type ServerStartOutput = serde_json::Map<String, serde_json::Value>;

pub type ServerStatusOutput = serde_json::Map<String, serde_json::Value>;

pub type ServerStopOutput = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SessionListOutput {
    pub items: Vec<AuthSession>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SessionRevokeInput {
    pub session: SessionId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SessionRevokeOutput {
    pub revoked: bool,
    pub session: SessionId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TokenCreateInput {
    pub file: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TokenCreateOutput {
    pub file: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TokenListOutput {
    pub items: Vec<TokenListOutputItemsItem>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TokenListOutputItemsItem {
    pub created: Time,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TokenRevokeInput {
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TokenRevokeOutput {
    pub label: String,
    pub revoked: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ViewDeleteInput {
    pub view: SavedViewId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ViewRenameInput {
    pub name: SavedViewName,
    pub view: SavedViewId,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ViewSaveInput {
    pub filter: SavedViewFilter,
    pub name: SavedViewName,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replace: Option<SavedViewId>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceExportInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceImportInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
}

pub type WorkspaceImportOutput = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceInitInput {
    #[serde(rename = "dangerously-take-key")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dangerously_take_key: Option<bool>,
    #[serde(rename = "default-branch")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(rename = "dry-run")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry_run: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

pub type WorkspaceInitOutput = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceInitTextInput {
    pub file: WorkspaceInitTextInputFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WorkspaceInitTextInputFile {
    #[serde(rename = "SKILL.md")]
    SKILLMd,
    #[serde(rename = "AGENTS.md")]
    AGENTSMd,
}

pub type WorkspaceInitTextOutput = String;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkspaceInstructionsOutput {
    pub actor: Actor,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

pub type WorkspaceVerifyOutput = serde_json::Map<String, serde_json::Value>;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueChangedInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issue: Option<IssueId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct IssueChangedPayload {
    pub at: String,
    pub author: Actor,
    pub commit: CommitHash,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<serde_json::Value>,
    pub issues: Vec<ChangedIssue>,
    pub operation: String,
    pub projects: Vec<ProjectKey>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ViewChangedInput {}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ViewChangedPayload {
    pub at: String,
    pub author: Actor,
    pub commit: CommitHash,
    pub items: Vec<SavedView>,
    pub operation: String,
    pub revision: SavedViewRevision,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureBadCursorOrNotFoundOrUnknownCommit {
    BadCursor(BadCursor),
    NotFound(NotFound),
    UnknownCommit(UnknownCommit),
}

impl From<BadCursor> for FailureBadCursorOrNotFoundOrUnknownCommit {
    fn from(failure: BadCursor) -> Self {
        FailureBadCursorOrNotFoundOrUnknownCommit::BadCursor(failure)
    }
}

impl From<NotFound> for FailureBadCursorOrNotFoundOrUnknownCommit {
    fn from(failure: NotFound) -> Self {
        FailureBadCursorOrNotFoundOrUnknownCommit::NotFound(failure)
    }
}

impl From<UnknownCommit> for FailureBadCursorOrNotFoundOrUnknownCommit {
    fn from(failure: UnknownCommit) -> Self {
        FailureBadCursorOrNotFoundOrUnknownCommit::UnknownCommit(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureNoProjectOrNotAfterMergeOrNotFoundOrNotInRepositoryOrNotOnDefaultBranchOrRepositoryChangedOrScanFailedOrUnknownStatus {
    NoProject(NoProject),
    NotAfterMerge {
        status: Status,
        statuses: Vec<Status>,
    },
    NotFound(NotFound),
    NotInRepository {
        commit: GitCommit,
    },
    NotOnDefaultBranch {
        commit: GitCommit,
    },
    RepositoryChanged {
        project: ProjectKey,
    },
    ScanFailed {
        problem: String,
    },
    UnknownStatus(UnknownStatus),
}

impl From<NoProject> for FailureNoProjectOrNotAfterMergeOrNotFoundOrNotInRepositoryOrNotOnDefaultBranchOrRepositoryChangedOrScanFailedOrUnknownStatus {
    fn from(failure: NoProject) -> Self {
        FailureNoProjectOrNotAfterMergeOrNotFoundOrNotInRepositoryOrNotOnDefaultBranchOrRepositoryChangedOrScanFailedOrUnknownStatus::NoProject(failure)
    }
}

impl From<NotFound> for FailureNoProjectOrNotAfterMergeOrNotFoundOrNotInRepositoryOrNotOnDefaultBranchOrRepositoryChangedOrScanFailedOrUnknownStatus {
    fn from(failure: NotFound) -> Self {
        FailureNoProjectOrNotAfterMergeOrNotFoundOrNotInRepositoryOrNotOnDefaultBranchOrRepositoryChangedOrScanFailedOrUnknownStatus::NotFound(failure)
    }
}

impl From<UnknownStatus> for FailureNoProjectOrNotAfterMergeOrNotFoundOrNotInRepositoryOrNotOnDefaultBranchOrRepositoryChangedOrScanFailedOrUnknownStatus {
    fn from(failure: UnknownStatus) -> Self {
        FailureNoProjectOrNotAfterMergeOrNotFoundOrNotInRepositoryOrNotOnDefaultBranchOrRepositoryChangedOrScanFailedOrUnknownStatus::UnknownStatus(failure)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReadyNotReadyReasonsItem {
    #[serde(rename = "category")]
    Category,
    #[serde(rename = "blocked")]
    Blocked,
    #[serde(rename = "children")]
    Children,
    #[serde(rename = "stacked")]
    Stacked,
    #[serde(rename = "assigned")]
    Assigned,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady {
    BaseNotMerged(BaseNotMerged),
    Held(Held),
    NoWorkingCopy(NoWorkingCopy),
    NotFound(NotFound),
    NotReady {
        blockers: Vec<IssueId>,
        category: Category,
        issue: IssueId,
        reasons: Vec<FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReadyNotReadyReasonsItem>,
        status: Status,
    },
}

impl From<BaseNotMerged> for FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady {
    fn from(failure: BaseNotMerged) -> Self {
        FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady::BaseNotMerged(failure)
    }
}

impl From<Held> for FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady {
    fn from(failure: Held) -> Self {
        FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady::Held(failure)
    }
}

impl From<NoWorkingCopy> for FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady {
    fn from(failure: NoWorkingCopy) -> Self {
        FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady::NoWorkingCopy(failure)
    }
}

impl From<NotFound> for FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady {
    fn from(failure: NotFound) -> Self {
        FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus {
    BaseNotMerged(BaseNotMerged),
    Cycle(Cycle),
    KeyConflict {
        issue: IssueId,
    },
    NoProject(NoProject),
    NotFound(NotFound),
    UnknownStatus(UnknownStatus),
}

impl From<BaseNotMerged> for FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus {
    fn from(failure: BaseNotMerged) -> Self {
        FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus::BaseNotMerged(failure)
    }
}

impl From<Cycle> for FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus {
    fn from(failure: Cycle) -> Self {
        FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus::Cycle(failure)
    }
}

impl From<NoProject> for FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus {
    fn from(failure: NoProject) -> Self {
        FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus::NoProject(failure)
    }
}

impl From<NotFound> for FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus {
    fn from(failure: NotFound) -> Self {
        FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus::NotFound(failure)
    }
}

impl From<UnknownStatus> for FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus {
    fn from(failure: UnknownStatus) -> Self {
        FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus::UnknownStatus(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved {
    BaseNotMerged(BaseNotMerged),
    Held(Held),
    HumanOnly(HumanOnly),
    NotClaimed(NotClaimed),
    NotFound(NotFound),
    Resolved(Resolved),
}

impl From<BaseNotMerged> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved {
    fn from(failure: BaseNotMerged) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved::BaseNotMerged(failure)
    }
}

impl From<Held> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved {
    fn from(failure: Held) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved::Held(failure)
    }
}

impl From<HumanOnly> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved {
    fn from(failure: HumanOnly) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved::HumanOnly(failure)
    }
}

impl From<NotClaimed> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved {
    fn from(failure: NotClaimed) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved::NotClaimed(failure)
    }
}

impl From<NotFound> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved {
    fn from(failure: NotFound) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved::NotFound(failure)
    }
}

impl From<Resolved> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved {
    fn from(failure: Resolved) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved::Resolved(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureNotFoundOrUnknownCommit {
    NotFound(NotFound),
    UnknownCommit(UnknownCommit),
}

impl From<NotFound> for FailureNotFoundOrUnknownCommit {
    fn from(failure: NotFound) -> Self {
        FailureNotFoundOrUnknownCommit::NotFound(failure)
    }
}

impl From<UnknownCommit> for FailureNotFoundOrUnknownCommit {
    fn from(failure: UnknownCommit) -> Self {
        FailureNotFoundOrUnknownCommit::UnknownCommit(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureCycleOrDuplicateKeyOrNoCompletedStatusOrNoProjectOrNotFoundOrSelfLinkOrTooManyRelationsOrUnknownKey {
    Cycle(Cycle),
    DuplicateKey {
        key: SourceKey,
    },
    NoCompletedStatus {
        project: ProjectKey,
    },
    NoProject(NoProject),
    NotFound(NotFound),
    SelfLink {
        key: SourceKey,
    },
    TooManyRelations {
        limit: i64,
    },
    UnknownKey {
        key: SourceKey,
    },
}

impl From<Cycle> for FailureCycleOrDuplicateKeyOrNoCompletedStatusOrNoProjectOrNotFoundOrSelfLinkOrTooManyRelationsOrUnknownKey {
    fn from(failure: Cycle) -> Self {
        FailureCycleOrDuplicateKeyOrNoCompletedStatusOrNoProjectOrNotFoundOrSelfLinkOrTooManyRelationsOrUnknownKey::Cycle(failure)
    }
}

impl From<NoProject> for FailureCycleOrDuplicateKeyOrNoCompletedStatusOrNoProjectOrNotFoundOrSelfLinkOrTooManyRelationsOrUnknownKey {
    fn from(failure: NoProject) -> Self {
        FailureCycleOrDuplicateKeyOrNoCompletedStatusOrNoProjectOrNotFoundOrSelfLinkOrTooManyRelationsOrUnknownKey::NoProject(failure)
    }
}

impl From<NotFound> for FailureCycleOrDuplicateKeyOrNoCompletedStatusOrNoProjectOrNotFoundOrSelfLinkOrTooManyRelationsOrUnknownKey {
    fn from(failure: NotFound) -> Self {
        FailureCycleOrDuplicateKeyOrNoCompletedStatusOrNoProjectOrNotFoundOrSelfLinkOrTooManyRelationsOrUnknownKey::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureBaseNotMergedOrCycleOrNotFoundOrSelfLink {
    BaseNotMerged(BaseNotMerged),
    Cycle(Cycle),
    NotFound(NotFound),
    SelfLink {},
}

impl From<BaseNotMerged> for FailureBaseNotMergedOrCycleOrNotFoundOrSelfLink {
    fn from(failure: BaseNotMerged) -> Self {
        FailureBaseNotMergedOrCycleOrNotFoundOrSelfLink::BaseNotMerged(failure)
    }
}

impl From<Cycle> for FailureBaseNotMergedOrCycleOrNotFoundOrSelfLink {
    fn from(failure: Cycle) -> Self {
        FailureBaseNotMergedOrCycleOrNotFoundOrSelfLink::Cycle(failure)
    }
}

impl From<NotFound> for FailureBaseNotMergedOrCycleOrNotFoundOrSelfLink {
    fn from(failure: NotFound) -> Self {
        FailureBaseNotMergedOrCycleOrNotFoundOrSelfLink::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureBadCursorOrUnknownCommit {
    BadCursor(BadCursor),
    UnknownCommit(UnknownCommit),
}

impl From<BadCursor> for FailureBadCursorOrUnknownCommit {
    fn from(failure: BadCursor) -> Self {
        FailureBadCursorOrUnknownCommit::BadCursor(failure)
    }
}

impl From<UnknownCommit> for FailureBadCursorOrUnknownCommit {
    fn from(failure: UnknownCommit) -> Self {
        FailureBadCursorOrUnknownCommit::UnknownCommit(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureNoProjectOrNotFound {
    NoProject(NoProject),
    NotFound(NotFound),
}

impl From<NoProject> for FailureNoProjectOrNotFound {
    fn from(failure: NoProject) -> Self {
        FailureNoProjectOrNotFound::NoProject(failure)
    }
}

impl From<NotFound> for FailureNoProjectOrNotFound {
    fn from(failure: NotFound) -> Self {
        FailureNoProjectOrNotFound::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound {
    BaseNotMerged(BaseNotMerged),
    Held(Held),
    HumanOnly(HumanOnly),
    NotFound(NotFound),
}

impl From<BaseNotMerged> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound {
    fn from(failure: BaseNotMerged) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound::BaseNotMerged(failure)
    }
}

impl From<Held> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound {
    fn from(failure: Held) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound::Held(failure)
    }
}

impl From<HumanOnly> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound {
    fn from(failure: HumanOnly) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound::HumanOnly(failure)
    }
}

impl From<NotFound> for FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound {
    fn from(failure: NotFound) -> Self {
        FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus {
    BaseNotMerged(BaseNotMerged),
    Cycle(Cycle),
    Held(Held),
    HumanOnly(HumanOnly),
    NotFound(NotFound),
    Stale {
        revision: i64,
    },
    UnknownStatus(UnknownStatus),
}

impl From<BaseNotMerged> for FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus {
    fn from(failure: BaseNotMerged) -> Self {
        FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus::BaseNotMerged(failure)
    }
}

impl From<Cycle> for FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus {
    fn from(failure: Cycle) -> Self {
        FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus::Cycle(failure)
    }
}

impl From<Held> for FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus {
    fn from(failure: Held) -> Self {
        FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus::Held(failure)
    }
}

impl From<HumanOnly> for FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus {
    fn from(failure: HumanOnly) -> Self {
        FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus::HumanOnly(failure)
    }
}

impl From<NotFound> for FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus {
    fn from(failure: NotFound) -> Self {
        FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus::NotFound(failure)
    }
}

impl From<UnknownStatus> for FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus {
    fn from(failure: UnknownStatus) -> Self {
        FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus::UnknownStatus(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureNotFinished {
    NotFinished {
        failure: serde_json::Value,
        issue: IssueId,
    },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFoundOrTooManySinks {
    AdminOnly(AdminOnly),
    InvalidWebhookUrl {
        reason: String,
    },
    NameTaken {
        name: NotificationSinkName,
    },
    NotFound(NotFound),
    TooManySinks {
        most: serde_json::Value,
    },
}

impl From<AdminOnly> for FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFoundOrTooManySinks {
    fn from(failure: AdminOnly) -> Self {
        FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFoundOrTooManySinks::AdminOnly(failure)
    }
}

impl From<NotFound> for FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFoundOrTooManySinks {
    fn from(failure: NotFound) -> Self {
        FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFoundOrTooManySinks::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureAdminOnlyOrNotFound {
    AdminOnly(AdminOnly),
    NotFound(NotFound),
}

impl From<AdminOnly> for FailureAdminOnlyOrNotFound {
    fn from(failure: AdminOnly) -> Self {
        FailureAdminOnlyOrNotFound::AdminOnly(failure)
    }
}

impl From<NotFound> for FailureAdminOnlyOrNotFound {
    fn from(failure: NotFound) -> Self {
        FailureAdminOnlyOrNotFound::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureAdminOnly {
    AdminOnly(AdminOnly),
}

impl From<AdminOnly> for FailureAdminOnly {
    fn from(failure: AdminOnly) -> Self {
        FailureAdminOnly::AdminOnly(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFound {
    AdminOnly(AdminOnly),
    InvalidWebhookUrl {
        reason: String,
    },
    NameTaken {
        name: NotificationSinkName,
    },
    NotFound(NotFound),
}

impl From<AdminOnly> for FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFound {
    fn from(failure: AdminOnly) -> Self {
        FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFound::AdminOnly(failure)
    }
}

impl From<NotFound> for FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFound {
    fn from(failure: NotFound) -> Self {
        FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFound::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound {
    ClaimsHeld(ClaimsHeld),
    HumanOnly(HumanOnly),
    InvalidRemote(InvalidRemote),
    KeyReserved(KeyReserved),
    RepositoryBound(RepositoryBound),
}

impl From<ClaimsHeld> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound {
    fn from(failure: ClaimsHeld) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound::ClaimsHeld(failure)
    }
}

impl From<HumanOnly> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound {
    fn from(failure: HumanOnly) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound::HumanOnly(failure)
    }
}

impl From<InvalidRemote> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound {
    fn from(failure: InvalidRemote) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound::InvalidRemote(failure)
    }
}

impl From<KeyReserved> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound {
    fn from(failure: KeyReserved) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound::KeyReserved(failure)
    }
}

impl From<RepositoryBound> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound {
    fn from(failure: RepositoryBound) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound::RepositoryBound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound {
    ClaimsHeld(ClaimsHeld),
    HumanOnly(HumanOnly),
    InvalidRemote(InvalidRemote),
    NoWorkingCopy(NoWorkingCopy),
    NotFound(NotFound),
    RepositoryBound(RepositoryBound),
}

impl From<ClaimsHeld> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound {
    fn from(failure: ClaimsHeld) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound::ClaimsHeld(failure)
    }
}

impl From<HumanOnly> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound {
    fn from(failure: HumanOnly) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound::HumanOnly(failure)
    }
}

impl From<InvalidRemote> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound {
    fn from(failure: InvalidRemote) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound::InvalidRemote(failure)
    }
}

impl From<NoWorkingCopy> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound {
    fn from(failure: NoWorkingCopy) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound::NoWorkingCopy(failure)
    }
}

impl From<NotFound> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound {
    fn from(failure: NotFound) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound::NotFound(failure)
    }
}

impl From<RepositoryBound> for FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound {
    fn from(failure: RepositoryBound) -> Self {
        FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound::RepositoryBound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound {
    ClaimsHeld(ClaimsHeld),
    HumanOnly(HumanOnly),
    KeyReserved(KeyReserved),
    NotFound(NotFound),
}

impl From<ClaimsHeld> for FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound {
    fn from(failure: ClaimsHeld) -> Self {
        FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound::ClaimsHeld(failure)
    }
}

impl From<HumanOnly> for FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound {
    fn from(failure: HumanOnly) -> Self {
        FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound::HumanOnly(failure)
    }
}

impl From<KeyReserved> for FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound {
    fn from(failure: KeyReserved) -> Self {
        FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound::KeyReserved(failure)
    }
}

impl From<NotFound> for FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound {
    fn from(failure: NotFound) -> Self {
        FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound::NotFound(failure)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUseInvalidMoveProblem {
    #[serde(rename = "missing")]
    Missing,
    #[serde(rename = "category")]
    Category,
    #[serde(rename = "merge")]
    Merge,
    #[serde(rename = "order")]
    Order,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse {
    ClaimsHeld(ClaimsHeld),
    DuplicateStatus {
        status: Status,
    },
    HumanOnly(HumanOnly),
    InvalidMove {
        r#move: Move,
        problem: FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUseInvalidMoveProblem,
        status: Status,
    },
    InvalidRemote(InvalidRemote),
    MergedBeforeBase(MergedBeforeBase),
    NoWorkingCopy(NoWorkingCopy),
    NotFound(NotFound),
    RepositoryBound(RepositoryBound),
    StatusInUse {
        issues: Vec<IssueId>,
        statuses: Vec<Status>,
    },
}

impl From<ClaimsHeld> for FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse {
    fn from(failure: ClaimsHeld) -> Self {
        FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse::ClaimsHeld(failure)
    }
}

impl From<HumanOnly> for FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse {
    fn from(failure: HumanOnly) -> Self {
        FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse::HumanOnly(failure)
    }
}

impl From<InvalidRemote> for FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse {
    fn from(failure: InvalidRemote) -> Self {
        FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse::InvalidRemote(failure)
    }
}

impl From<MergedBeforeBase> for FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse {
    fn from(failure: MergedBeforeBase) -> Self {
        FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse::MergedBeforeBase(failure)
    }
}

impl From<NoWorkingCopy> for FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse {
    fn from(failure: NoWorkingCopy) -> Self {
        FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse::NoWorkingCopy(failure)
    }
}

impl From<NotFound> for FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse {
    fn from(failure: NotFound) -> Self {
        FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse::NotFound(failure)
    }
}

impl From<RepositoryBound> for FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse {
    fn from(failure: RepositoryBound) -> Self {
        FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse::RepositoryBound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureNoUi {
    NoUi {
        message: String,
    },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureAlreadyRunningOrPortInUseOrRunsWithOtherSettings {
    AlreadyRunning {
        message: String,
        pid: i64,
    },
    PortInUse {
        message: String,
        port: i64,
    },
    RunsWithOtherSettings {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        origin: Option<String>,
        pid: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        ui: Option<i64>,
    },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureNotFound {
    NotFound(NotFound),
}

impl From<NotFound> for FailureNotFound {
    fn from(failure: NotFound) -> Self {
        FailureNotFound::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureFileExistsOrInDataFolderOrLabelTakenOrNotAbsolute {
    FileExists {
        file: String,
    },
    InDataFolder {
        file: String,
    },
    LabelTaken {
        label: String,
    },
    NotAbsolute {
        file: String,
    },
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureNameTakenOrNotFound {
    NameTaken(NameTaken),
    NotFound(NotFound),
}

impl From<NameTaken> for FailureNameTakenOrNotFound {
    fn from(failure: NameTaken) -> Self {
        FailureNameTakenOrNotFound::NameTaken(failure)
    }
}

impl From<NotFound> for FailureNameTakenOrNotFound {
    fn from(failure: NotFound) -> Self {
        FailureNameTakenOrNotFound::NotFound(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureNameTakenOrNotFoundOrRenamedOrTooManyViews {
    NameTaken(NameTaken),
    NotFound(NotFound),
    Renamed {
        name: SavedViewName,
        view: SavedViewId,
    },
    TooManyViews(TooManyViews),
}

impl From<NameTaken> for FailureNameTakenOrNotFoundOrRenamedOrTooManyViews {
    fn from(failure: NameTaken) -> Self {
        FailureNameTakenOrNotFoundOrRenamedOrTooManyViews::NameTaken(failure)
    }
}

impl From<NotFound> for FailureNameTakenOrNotFoundOrRenamedOrTooManyViews {
    fn from(failure: NotFound) -> Self {
        FailureNameTakenOrNotFoundOrRenamedOrTooManyViews::NotFound(failure)
    }
}

impl From<TooManyViews> for FailureNameTakenOrNotFoundOrRenamedOrTooManyViews {
    fn from(failure: TooManyViews) -> Self {
        FailureNameTakenOrNotFoundOrRenamedOrTooManyViews::TooManyViews(failure)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "_tag")]
pub enum FailureClaimsHeldOrHumanOnlyOrKeyReserved {
    ClaimsHeld(ClaimsHeld),
    HumanOnly(HumanOnly),
    KeyReserved(KeyReserved),
}

impl From<ClaimsHeld> for FailureClaimsHeldOrHumanOnlyOrKeyReserved {
    fn from(failure: ClaimsHeld) -> Self {
        FailureClaimsHeldOrHumanOnlyOrKeyReserved::ClaimsHeld(failure)
    }
}

impl From<HumanOnly> for FailureClaimsHeldOrHumanOnlyOrKeyReserved {
    fn from(failure: HumanOnly) -> Self {
        FailureClaimsHeldOrHumanOnlyOrKeyReserved::HumanOnly(failure)
    }
}

impl From<KeyReserved> for FailureClaimsHeldOrHumanOnlyOrKeyReserved {
    fn from(failure: KeyReserved) -> Self {
        FailureClaimsHeldOrHumanOnlyOrKeyReserved::KeyReserved(failure)
    }
}

pub fn auth_login<C>() -> acid_cat_core::Capability<C, AuthLoginInput, AuthLoginOutput, acid_cat_core::NoFailure, AuthLoginInput> {
    acid_cat_core::Capability::new("auth.login", "Authenticate this machine with a hosted Quadratique workspace using OAuth device-code flow (or `--token-file`), save the credential and cached canonical remotes under `$XDG_CONFIG_HOME/quadratique/` (`0700`/`0600`), and record a stable machine ID. Never writes into a repository.")
        .audience(["cli"])
        .input_schema::<AuthLoginInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "label": {
                    "description": "Optional label for the personal access token minted for this machine.",
                    "maxLength": 32,
                    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                    "type": "string"
                },
                "no-open": {
                    "default": false,
                    "description": "Print the verification URL and user code without opening a browser.",
                    "type": "boolean"
                },
                "token-file": {
                    "description": "Save an existing personal or workspace token from this file instead of running device-code login.",
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                },
                "url": {
                    "description": "Hosted Quadratique workspace URL (HTTPS, or loopback HTTP for local testing).",
                    "maxLength": 2048,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "url"
            ],
            "title": "AuthLoginInput",
            "type": "object"
        }))
        .output_schema::<AuthLoginOutput>(serde_json::json!({
            "title": "AuthLogin",
            "type": "object"
        }))
}

pub fn history_query<C>() -> acid_cat_core::Capability<C, HistoryQueryInput, HistoryQueryOutput, FailureBadCursorOrNotFoundOrUnknownCommit, HistoryQueryInput> {
    acid_cat_core::Capability::new("history.query", "List the changes to one issue, to one project, or to the whole board, newest first, from `asOf` back: who made each, with which operation and reason, from which branch and worktree, and the exact field changes. A commit that changed several issues gives one change for each. Changes nothing.")
        .read_only()
        .audience(["cli", "mcp", "socket", "web"])
        .input_schema::<HistoryQueryInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "asOf": {
                    "$ref": "#/$defs/AsOf"
                },
                "cursor": {
                    "description": "The `nextCursor` of the previous page of the same listing, else `BadCursor`.",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                },
                "issue": {
                    "$ref": "#/$defs/IssueId"
                },
                "limit": {
                    "default": 50,
                    "maximum": 200,
                    "minimum": 1,
                    "type": "integer"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey",
                    "description": "Default: every project."
                }
            },
            "title": "HistoryQueryInput",
            "type": "object"
        }))
        .output_schema::<HistoryQueryOutput>(serde_json::json!({
            "properties": {
                "items": {
                    "items": {
                        "$ref": "#/$defs/Change"
                    },
                    "maxItems": 200,
                    "type": "array"
                },
                "nextCursor": {
                    "description": "Give it as `cursor` to get the next page. Absent on the last page.",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "items"
            ],
            "title": "ChangePage",
            "type": "object"
        }))
        .failure_schemas::<FailureBadCursorOrNotFoundOrUnknownCommit, &str>([
            ("BadCursor", serde_json::json!({
                "$ref": "#/$defs/BadCursor"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("UnknownCommit", serde_json::json!({
                "$ref": "#/$defs/UnknownCommit"
            })),
        ])
}

pub fn issue_advance<C>() -> acid_cat_core::Capability<C, IssueAdvanceInput, IssueAdvanceOutput, FailureNoProjectOrNotAfterMergeOrNotFoundOrNotInRepositoryOrNotOnDefaultBranchOrRepositoryChangedOrScanFailedOrUnknownStatus, IssueAdvanceInput> {
    acid_cat_core::Capability::new("issue.advance", "For a deploy script on the machine that runs the server: move every issue that landed up to `commit` and waits after the merge to `status`. `status` comes after the workflow's `merge` status and is not of the canceled category, else `NotAfterMerge`. The call first runs one look at the project's git repository and waits for its outcome: `ScanFailed` when the look fails or its git times out, and nothing moves. `commit` must be the hash of a commit in the repository, not of a tag that points to one (`NotInRepository`; a project with no repository has none), and the default branch or its upstream, as the look read them, must reach it (`NotOnDefaultBranch`). An issue landed up to `commit` when the ref watcher recorded at least one landing of it in the project, and every one of them is `commit` or an ancestor of it. Each such issue that is unresolved and in the `merge` status, or after it and before `status`, moves to `status` when the rules of `issue.update` let the caller move it. An unresolved issue before `status` that has a landing and did not move is left: it is before the `merge` status, the caller may not move it, an issue it is stacked on is not merged, or it has a landing that `commit` lacks. Issues at or after `status`, and resolved issues, are in neither list. After a rewrite of the default branch, an issue whose old landing is no longer in the history is never moved: move it by hand. A landing the watcher never saw, such as one before its first look at the project or a branch deleted before its next look, is missed: move that issue by hand. `RepositoryChanged` when the project was bound to another repository or default branch during the call, and nothing moves. Reads the repository, never writes to it, and never fetches: fetch first. The same call again moves nothing. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.")
        .audience(["cli", "socket"])
        .input_schema::<IssueAdvanceInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "commit": {
                    "$ref": "#/$defs/GitCommit",
                    "description": "The git commit that was deployed."
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey",
                    "description": "The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`."
                },
                "reason": {
                    "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation.",
                    "maxLength": 500,
                    "minLength": 1,
                    "type": "string"
                },
                "status": {
                    "$ref": "#/$defs/Status",
                    "description": "The status to move the issues to, after the workflow's `merge` status, such as `deployed`."
                }
            },
            "required": [
                "commit",
                "status"
            ],
            "title": "IssueAdvanceInput",
            "type": "object"
        }))
        .output_schema::<IssueAdvanceOutput>(serde_json::json!({
            "properties": {
                "left": {
                    "$ref": "#/$defs/IssueIds",
                    "description": "The unresolved issues before `status`, with a landing in the project, that the call did not move: before the `merge` status, not movable by the caller, or with a landing that `commit` lacks. Empty when every such issue moved."
                },
                "moved": {
                    "$ref": "#/$defs/IssueIds",
                    "description": "The issues the call moved to `status`."
                }
            },
            "required": [
                "moved",
                "left"
            ],
            "title": "IssuesAdvanced",
            "type": "object"
        }))
        .failure_schemas::<FailureNoProjectOrNotAfterMergeOrNotFoundOrNotInRepositoryOrNotOnDefaultBranchOrRepositoryChangedOrScanFailedOrUnknownStatus, &str>([
            ("NoProject", serde_json::json!({
                "$ref": "#/$defs/NoProject"
            })),
            ("NotAfterMerge", serde_json::json!({
                "properties": {
                    "status": {
                        "$ref": "#/$defs/Status"
                    },
                    "statuses": {
                        "description": "The statuses after the workflow's `merge` status that are not of the canceled category. Empty when the workflow has no `merge` move.",
                        "items": {
                            "$ref": "#/$defs/Status"
                        },
                        "maxItems": 20,
                        "type": "array"
                    }
                },
                "required": [
                    "status",
                    "statuses"
                ],
                "type": "object"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("NotInRepository", serde_json::json!({
                "properties": {
                    "commit": {
                        "$ref": "#/$defs/GitCommit"
                    }
                },
                "required": [
                    "commit"
                ],
                "type": "object"
            })),
            ("NotOnDefaultBranch", serde_json::json!({
                "properties": {
                    "commit": {
                        "$ref": "#/$defs/GitCommit"
                    }
                },
                "required": [
                    "commit"
                ],
                "type": "object"
            })),
            ("RepositoryChanged", serde_json::json!({
                "properties": {
                    "project": {
                        "$ref": "#/$defs/ProjectKey"
                    }
                },
                "required": [
                    "project"
                ],
                "type": "object"
            })),
            ("ScanFailed", serde_json::json!({
                "properties": {
                    "problem": {
                        "description": "What git or the store answered.",
                        "maxLength": 500,
                        "minLength": 1,
                        "type": "string"
                    }
                },
                "required": [
                    "problem"
                ],
                "type": "object"
            })),
            ("UnknownStatus", serde_json::json!({
                "$ref": "#/$defs/UnknownStatus"
            })),
        ])
}

pub fn issue_claim<C>() -> acid_cat_core::Capability<C, IssueClaimInput, IssueAnswer, FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady, IssueClaimInput> {
    acid_cat_core::Capability::new("issue.claim", "Take a ready issue, atomically: no two callers can hold it. The only way to start a claim. Records the caller, its branch and its worktree, and moves the issue to the workflow's `claim` status. The holder is as `Claim` defines it, from any worktree of its session; its repeated call changes nothing and keeps the claim's branch and worktree. Fails with `Held`, naming the holder, when someone else holds it; with `NotReady`, giving the reasons and the unresolved blockers, when it is not ready; and with `NoWorkingCopy` when the caller is not in a git worktree on a branch, or not in `worktree` of the project. Like every move, it fails with `BaseNotMerged` when it would put the issue at the `merge` status or later while an issue it is stacked on is not merged. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.")
        .audience(["cli", "mcp", "socket"])
        .input_schema::<IssueClaimInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "issue": {
                    "$ref": "#/$defs/IssueId"
                },
                "worktree": {
                    "description": "The worktree to work in, when not the caller's folder; later calls act from it.",
                    "maxLength": 4096,
                    "minLength": 1,
                    "pattern": "^/",
                    "type": "string"
                }
            },
            "required": [
                "issue"
            ],
            "title": "IssueClaimInput",
            "type": "object"
        }))
        .output_schema::<IssueAnswer>(serde_json::json!({
            "$ref": "#/$defs/IssueAnswer"
        }))
        .failure_schemas::<FailureBaseNotMergedOrHeldOrNoWorkingCopyOrNotFoundOrNotReady, &str>([
            ("BaseNotMerged", serde_json::json!({
                "$ref": "#/$defs/BaseNotMerged"
            })),
            ("Held", serde_json::json!({
                "$ref": "#/$defs/Held"
            })),
            ("NoWorkingCopy", serde_json::json!({
                "$ref": "#/$defs/NoWorkingCopy"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("NotReady", serde_json::json!({
                "properties": {
                    "blockers": {
                        "items": {
                            "$ref": "#/$defs/IssueId"
                        },
                        "type": "array"
                    },
                    "category": {
                        "$ref": "#/$defs/Category"
                    },
                    "issue": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "reasons": {
                        "description": "`category`: the status is not of the unstarted category. `blocked`: an issue in `blockers` is unresolved. `children`: a child is unresolved. `stacked`: an issue in `blockers` that it is stacked on is before review or canceled, or the caller's branch does not contain its branch. `assigned`: the issue is assigned, and not to the caller: the human, or the caller's role.",
                        "items": {
                            "enum": [
                                "category",
                                "blocked",
                                "children",
                                "stacked",
                                "assigned"
                            ],
                            "type": "string"
                        },
                        "maxItems": 5,
                        "type": "array"
                    },
                    "status": {
                        "$ref": "#/$defs/Status"
                    }
                },
                "required": [
                    "issue",
                    "status",
                    "category",
                    "reasons",
                    "blockers"
                ],
                "type": "object"
            })),
        ])
}

pub fn issue_create<C>() -> acid_cat_core::Capability<C, IssueCreateInput, IssueCreateOutput, FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus, IssueCreateInput> {
    acid_cat_core::Capability::new("issue.create", "Create an issue; the server gives its id. With `key`, a repeated call gives the issue of the first call and creates nothing; the same key with a different input fails with `KeyConflict`. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.")
        .audience(["cli", "mcp", "socket", "web", "webmcp"])
        .input_schema::<IssueCreateInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "acceptance": {
                    "description": "The acceptance criteria: when the issue is done.",
                    "maxLength": 20000,
                    "minLength": 1,
                    "pattern": "\\S",
                    "type": "string"
                },
                "assignee": {
                    "$ref": "#/$defs/Assignee"
                },
                "description": {
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "discoveredFrom": {
                    "$ref": "#/$defs/IssueId",
                    "description": "The issue during whose work this one was found. Adds the relation `discovered-from`, a record that changes nothing else."
                },
                "due": {
                    "$ref": "#/$defs/Date"
                },
                "key": {
                    "description": "A key that the client chooses, unique to this issue.",
                    "maxLength": 128,
                    "minLength": 1,
                    "type": "string"
                },
                "labels": {
                    "items": {
                        "$ref": "#/$defs/Label"
                    },
                    "maxItems": 20,
                    "type": "array"
                },
                "milestone": {
                    "maxLength": 64,
                    "minLength": 1,
                    "type": "string"
                },
                "notes": {
                    "description": "The first note, by the caller.",
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "parent": {
                    "$ref": "#/$defs/IssueId"
                },
                "priority": {
                    "$ref": "#/$defs/Priority",
                    "default": 0
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey",
                    "description": "The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`."
                },
                "stackedOn": {
                    "$ref": "#/$defs/IssueId",
                    "description": "The issue whose branch this one's branch starts from. Adds the relation `stacked-on`, as `issue.link` does: a loop of waits fails with `Cycle`, and a `status` at the `merge` status or later fails with `BaseNotMerged` while that issue is not merged."
                },
                "status": {
                    "$ref": "#/$defs/Status",
                    "description": "A status of the project's workflow, else `UnknownStatus`. Default: its first status of the unstarted category."
                },
                "title": {
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "title",
                "acceptance"
            ],
            "title": "IssueCreateInput",
            "type": "object"
        }))
        .output_schema::<IssueCreateOutput>(serde_json::json!({
            "properties": {
                "created": {
                    "description": "False when `key` matched an earlier call.",
                    "type": "boolean"
                },
                "issue": {
                    "$ref": "#/$defs/IssueSummary"
                }
            },
            "required": [
                "issue",
                "created"
            ],
            "title": "IssueCreated",
            "type": "object"
        }))
        .failure_schemas::<FailureBaseNotMergedOrCycleOrKeyConflictOrNoProjectOrNotFoundOrUnknownStatus, &str>([
            ("BaseNotMerged", serde_json::json!({
                "$ref": "#/$defs/BaseNotMerged"
            })),
            ("Cycle", serde_json::json!({
                "$ref": "#/$defs/Cycle"
            })),
            ("KeyConflict", serde_json::json!({
                "properties": {
                    "issue": {
                        "$ref": "#/$defs/IssueId"
                    }
                },
                "required": [
                    "issue"
                ],
                "type": "object"
            })),
            ("NoProject", serde_json::json!({
                "$ref": "#/$defs/NoProject"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("UnknownStatus", serde_json::json!({
                "$ref": "#/$defs/UnknownStatus"
            })),
        ])
}

pub fn issue_finish<C>() -> acid_cat_core::Capability<C, IssueFinishInput, IssueAnswer, FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved, IssueFinishInput> {
    acid_cat_core::Capability::new("issue.finish", "Finish the work on an issue, with evidence of what was checked. The first case that applies decides. An issue of the canceled category: `Resolved`. Of the completed category, or in the workflow's `merge` status: success, and nothing changes, so a repeat is safe. An agent, on an issue assigned to the human: `HumanOnly`. `humanWords` and `confidence` work as in `issue.update`. An agent that does not hold the issue: `Held` when someone else holds it, `NotClaimed` when nobody does. The holder (as for `issue.claim`, from any worktree of its session), when the claim's branch is not the default branch: the issue moves to the `review` status, keeps its claim and takes the evidence; in the `review` status only the evidence changes. Otherwise (the holder on the default branch, or the human): the claim ends, and the issue moves to the workflow's `merge` status and takes the evidence; in a workflow with no `merge` move, to its first completed status, or, with none of those either, to the `review` status, and the claim stays. In either case, when the status the move ends in is the workflow's `merge` status or a later status that is not canceled, it fails with `BaseNotMerged` while an issue it is stacked on is not merged. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.")
        .audience(["cli", "mcp", "socket", "web"])
        .input_schema::<IssueFinishInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "confidence": {
                    "description": "`high` only when the words clearly authorize the move without interpretation; otherwise ask the human.",
                    "enum": [
                        "high",
                        "medium",
                        "low"
                    ],
                    "type": "string"
                },
                "evidence": {
                    "description": "What was checked, and how: commands, results, links.",
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "humanWords": {
                    "description": "What the human said to you in this session about this issue, quoted. Needs `confidence`.",
                    "maxLength": 400,
                    "minLength": 1,
                    "pattern": "[^\\s\\u200B-\\u200D\\u2060\\uFEFF]",
                    "type": "string"
                },
                "issue": {
                    "$ref": "#/$defs/IssueId"
                }
            },
            "required": [
                "issue",
                "evidence"
            ],
            "title": "IssueFinishInput",
            "type": "object"
        }))
        .output_schema::<IssueAnswer>(serde_json::json!({
            "$ref": "#/$defs/IssueAnswer"
        }))
        .failure_schemas::<FailureBaseNotMergedOrHeldOrHumanOnlyOrNotClaimedOrNotFoundOrResolved, &str>([
            ("BaseNotMerged", serde_json::json!({
                "$ref": "#/$defs/BaseNotMerged"
            })),
            ("Held", serde_json::json!({
                "$ref": "#/$defs/Held"
            })),
            ("HumanOnly", serde_json::json!({
                "$ref": "#/$defs/HumanOnly"
            })),
            ("NotClaimed", serde_json::json!({
                "$ref": "#/$defs/NotClaimed"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("Resolved", serde_json::json!({
                "$ref": "#/$defs/Resolved"
            })),
        ])
}

pub fn issue_get<C>() -> acid_cat_core::Capability<C, IssueGetInput, IssueAnswer, FailureNotFoundOrUnknownCommit, IssueGetInput> {
    acid_cat_core::Capability::new("issue.get", "Give one issue with its body, relations and children; `history.query` with `issue` gives its changes. With `asOf`, as it was then. Changes nothing.")
        .read_only()
        .audience(["cli", "mcp", "socket", "web", "webmcp"])
        .input_schema::<IssueGetInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "asOf": {
                    "$ref": "#/$defs/AsOf"
                },
                "issue": {
                    "$ref": "#/$defs/IssueId"
                }
            },
            "required": [
                "issue"
            ],
            "title": "IssueGetInput",
            "type": "object"
        }))
        .output_schema::<IssueAnswer>(serde_json::json!({
            "$ref": "#/$defs/IssueAnswer"
        }))
        .failure_schemas::<FailureNotFoundOrUnknownCommit, &str>([
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("UnknownCommit", serde_json::json!({
                "$ref": "#/$defs/UnknownCommit"
            })),
        ])
}

pub fn issue_import<C>() -> acid_cat_core::Capability<C, IssueImportInput, IssueImportOutput, FailureCycleOrDuplicateKeyOrNoCompletedStatusOrNoProjectOrNotFoundOrSelfLinkOrTooManyRelationsOrUnknownKey, IssueImportInput> {
    acid_cat_core::Capability::new("issue.import", "Import the issues of one source, such as a linter, a scanner or an error tracker, into one project: each becomes an issue with the source `source` and its `key`, and (project, source, key) names at most one issue. By key: no issue yet, create one in the workflow's first unstarted status; an open issue, change the title, description, links, labels, assignee and priority that the import gives where they differ, and nothing else; an issue of the completed category, it came back: it returns to the first unstarted status, and loses the evidence that an import wrote when it finished it (evidence that anyone wrote since stays); an issue of the canceled category: leave it, a person overruled it. When `complete`, each open issue of the source and project whose key the import lacks moves to the workflow's first status of the completed category, with evidence that names the import, and its claim ends (`NoCompletedStatus` when the workflow has none), unless that status is the workflow's `merge` status or after it and an issue it is stacked on is not merged: such an issue stays as it is and is in `left`, and an issue that the import finishes releases the held landings stacked on it; an import that is not complete finishes nothing. An issue that gives `relations` and is not canceled gets exactly those of the relations that imports made from it: the import adds the new ones and removes the others, and never touches a relation made by hand. Each names another key of the source, in this import or imported before (`UnknownKey` otherwise, `SelfLink` for its own key); a new `blocks` fails with `Cycle` when issues would wait on each other, and `TooManyRelations` when the import adds more than `limit` relations. A failure changes nothing. `DuplicateKey` when two issues have one key. The same import again changes nothing. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.")
        .audience(["cli", "socket", "web"])
        .input_schema::<IssueImportInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "complete": {
                    "default": true,
                    "description": "The import holds every issue of the source for the project, so an issue it lacks is gone.",
                    "type": "boolean"
                },
                "issues": {
                    "description": "Every issue of the source.",
                    "items": {
                        "$ref": "#/$defs/ImportedIssue"
                    },
                    "maxItems": 2000,
                    "type": "array"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey",
                    "description": "The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`."
                },
                "source": {
                    "$ref": "#/$defs/SourceName"
                }
            },
            "required": [
                "source",
                "issues"
            ],
            "title": "IssueImportInput",
            "type": "object"
        }))
        .output_schema::<IssueImportOutput>(serde_json::json!({
            "properties": {
                "created": {
                    "$ref": "#/$defs/IssueIds"
                },
                "finished": {
                    "$ref": "#/$defs/IssueIds"
                },
                "left": {
                    "$ref": "#/$defs/IssueIds",
                    "description": "The issues of the source that the import itself did not change: of issues in the import, unchanged or canceled; of issues the complete import lacks, those it could not finish because an issue they are stacked on is not merged. A move that a released held landing makes in the same write does not take an issue out of this list."
                },
                "reopened": {
                    "$ref": "#/$defs/IssueIds"
                },
                "updated": {
                    "$ref": "#/$defs/IssueIds"
                }
            },
            "required": [
                "created",
                "updated",
                "reopened",
                "finished",
                "left"
            ],
            "title": "IssuesImported",
            "type": "object"
        }))
        .failure_schemas::<FailureCycleOrDuplicateKeyOrNoCompletedStatusOrNoProjectOrNotFoundOrSelfLinkOrTooManyRelationsOrUnknownKey, &str>([
            ("Cycle", serde_json::json!({
                "$ref": "#/$defs/Cycle"
            })),
            ("DuplicateKey", serde_json::json!({
                "properties": {
                    "key": {
                        "$ref": "#/$defs/SourceKey"
                    }
                },
                "required": [
                    "key"
                ],
                "type": "object"
            })),
            ("NoCompletedStatus", serde_json::json!({
                "properties": {
                    "project": {
                        "$ref": "#/$defs/ProjectKey"
                    }
                },
                "required": [
                    "project"
                ],
                "type": "object"
            })),
            ("NoProject", serde_json::json!({
                "$ref": "#/$defs/NoProject"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("SelfLink", serde_json::json!({
                "properties": {
                    "key": {
                        "$ref": "#/$defs/SourceKey"
                    }
                },
                "required": [
                    "key"
                ],
                "type": "object"
            })),
            ("TooManyRelations", serde_json::json!({
                "properties": {
                    "limit": {
                        "minimum": 1,
                        "type": "integer"
                    }
                },
                "required": [
                    "limit"
                ],
                "type": "object"
            })),
            ("UnknownKey", serde_json::json!({
                "properties": {
                    "key": {
                        "$ref": "#/$defs/SourceKey"
                    }
                },
                "required": [
                    "key"
                ],
                "type": "object"
            })),
        ])
}

pub fn issue_link<C>() -> acid_cat_core::Capability<C, IssueLinkInput, IssueLinkOutput, FailureBaseNotMergedOrCycleOrNotFoundOrSelfLink, IssueLinkInput> {
    acid_cat_core::Capability::new("issue.link", "Add the relation `issue <kind> target`, or remove it with `remove`. Adding a relation that exists, or removing one that does not, changes nothing. `SelfLink` when the issue is the target. A `blocks` or a `stacked-on` fails with `Cycle` when issues would wait on each other through blockers, children, ancestors and the issues they are stacked on. A new `stacked-on` fails with `BaseNotMerged` when `issue` is at the workflow's `merge` status or a later status that is not canceled, and `target` is not merged (a canceled `target` is not merged). An issue waits on its unresolved children, on its blockers and on the blockers of its ancestors, so a parent cannot block its own child. Removing a relation is how an issue stops waiting on one that stays open. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.")
        .audience(["cli", "mcp", "socket", "web", "webmcp"])
        .input_schema::<IssueLinkInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "issue": {
                    "$ref": "#/$defs/IssueId"
                },
                "kind": {
                    "$ref": "#/$defs/RelationKind"
                },
                "remove": {
                    "default": false,
                    "type": "boolean"
                },
                "target": {
                    "$ref": "#/$defs/IssueId"
                }
            },
            "required": [
                "issue",
                "kind",
                "target"
            ],
            "title": "IssueLinkInput",
            "type": "object"
        }))
        .output_schema::<IssueLinkOutput>(serde_json::json!({
            "properties": {
                "issue": {
                    "$ref": "#/$defs/IssueSummary"
                },
                "relations": {
                    "items": {
                        "$ref": "#/$defs/Relation"
                    },
                    "type": "array"
                }
            },
            "required": [
                "issue",
                "relations"
            ],
            "title": "IssueRelations",
            "type": "object"
        }))
        .failure_schemas::<FailureBaseNotMergedOrCycleOrNotFoundOrSelfLink, &str>([
            ("BaseNotMerged", serde_json::json!({
                "$ref": "#/$defs/BaseNotMerged"
            })),
            ("Cycle", serde_json::json!({
                "$ref": "#/$defs/Cycle"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("SelfLink", serde_json::json!({
                "type": "object"
            })),
        ])
}

pub fn issue_list<C>() -> acid_cat_core::Capability<C, IssueListInput, IssueListOutput, FailureBadCursorOrUnknownCommit, IssueListInput> {
    acid_cat_core::Capability::new("issue.list", "List issues of every project that match every filter given, by order. `where` filters on the fields of an issue's summary that the store holds, such as `project`, `status`, `category`, `priority`, `parent` and `labels`, in the store's query. With `asOf`, the board as it was then. Changes nothing.")
        .read_only()
        .audience(["cli", "mcp", "socket", "web", "webmcp"])
        .input_schema::<IssueListInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "asOf": {
                    "$ref": "#/$defs/AsOf"
                },
                "assignee": {
                    "$ref": "#/$defs/Assignee"
                },
                "claim": {
                    "description": "`mine`: held by the caller's session (an agent's `harness` and `session`), or by its name in its worktree. `any`: claimed by anyone. `none`: unclaimed.",
                    "enum": [
                        "mine",
                        "any",
                        "none"
                    ],
                    "type": "string"
                },
                "cursor": {
                    "description": "The `nextCursor` of the previous page of the same listing, else `BadCursor`.",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                },
                "limit": {
                    "default": 50,
                    "maximum": 200,
                    "minimum": 1,
                    "type": "integer"
                },
                "milestone": {
                    "description": "Only issues with this milestone.",
                    "maxLength": 64,
                    "minLength": 1,
                    "type": "string"
                },
                "ready": {
                    "description": "`ready` is computed for the caller, never stored, so it is not a field of `where`: the server reads the issues that match the other filters and keeps those whose `ready` has this value.",
                    "type": "boolean"
                },
                "source": {
                    "$ref": "#/$defs/SourceName",
                    "description": "Only issues imported from this source."
                },
                "text": {
                    "description": "Words that the title or the description contains.",
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                },
                "where": {
                    "description": "Each filter keeps the items whose field is or contains one of the values (op =), or none of the values (op !=).",
                    "items": {
                        "anyOf": [
                            {
                                "properties": {
                                    "field": {
                                        "const": "category"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "$ref": "#/$defs/Category"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "id"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "$ref": "#/$defs/IssueId"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "labels"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "$ref": "#/$defs/Label"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "order"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "description": "The position of the issue in lists and boards. Lower comes first.",
                                            "type": "number"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "parent"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "$ref": "#/$defs/IssueId"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "priority"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "$ref": "#/$defs/Priority"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "project"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "$ref": "#/$defs/ProjectKey"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "revision"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "description": "Grows by one with each change to the issue's own fields, claims and status moves included; relations leave it. `issue.update` takes it.",
                                            "minimum": 1,
                                            "type": "integer"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "status"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "$ref": "#/$defs/Status"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "title"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "maxLength": 200,
                                            "minLength": 1,
                                            "type": "string"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            },
                            {
                                "properties": {
                                    "field": {
                                        "const": "updatedAt"
                                    },
                                    "op": {
                                        "enum": [
                                            "=",
                                            "!="
                                        ]
                                    },
                                    "values": {
                                        "items": {
                                            "format": "date-time",
                                            "type": "string"
                                        },
                                        "minItems": 1,
                                        "type": "array"
                                    }
                                },
                                "required": [
                                    "field",
                                    "op",
                                    "values"
                                ],
                                "type": "object"
                            }
                        ]
                    },
                    "maxItems": 500,
                    "type": "array"
                }
            },
            "title": "IssueListInput",
            "type": "object"
        }))
        .output_schema::<IssueListOutput>(serde_json::json!({
            "properties": {
                "items": {
                    "items": {
                        "$ref": "#/$defs/IssueSummary"
                    },
                    "maxItems": 200,
                    "type": "array"
                },
                "nextCursor": {
                    "description": "Give it as `cursor` to get the next page. Absent on the last page.",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "items"
            ],
            "title": "IssueSummaryPage",
            "type": "object"
        }))
        .failure_schemas::<FailureBadCursorOrUnknownCommit, &str>([
            ("BadCursor", serde_json::json!({
                "$ref": "#/$defs/BadCursor"
            })),
            ("UnknownCommit", serde_json::json!({
                "$ref": "#/$defs/UnknownCommit"
            })),
        ])
}

pub fn issue_ready<C>() -> acid_cat_core::Capability<C, IssueReadyInput, IssueReadyOutput, FailureNoProjectOrNotFound, IssueReadyInput> {
    acid_cat_core::Capability::new("issue.ready", "List the issues that the caller can start now: a status of the unstarted category, unclaimed, every blocker and child resolved, no ancestor blocked, and assigned to nobody or to the caller: the human, or the caller's role. The issues assigned to the caller first, then the unassigned ones; in each, most urgent first, then by order; at most `limit`. Changes nothing.")
        .read_only()
        .audience(["cli", "mcp", "socket"])
        .input_schema::<IssueReadyInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "labels": {
                    "description": "Only issues with every one of these labels.",
                    "items": {
                        "$ref": "#/$defs/Label"
                    },
                    "maxItems": 10,
                    "type": "array"
                },
                "limit": {
                    "default": 5,
                    "maximum": 50,
                    "minimum": 1,
                    "type": "integer"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey",
                    "description": "The project. Default: the project bound to the repository of the caller's working directory; with none, the call fails with `NoProject`: give `project`, or bind the repository with `project.create` or `project.update`."
                }
            },
            "title": "IssueReadyInput",
            "type": "object"
        }))
        .output_schema::<IssueReadyOutput>(serde_json::json!({
            "properties": {
                "items": {
                    "items": {
                        "$ref": "#/$defs/IssueSummary"
                    },
                    "maxItems": 50,
                    "type": "array"
                }
            },
            "required": [
                "items"
            ],
            "title": "ReadyIssues",
            "type": "object"
        }))
        .failure_schemas::<FailureNoProjectOrNotFound, &str>([
            ("NoProject", serde_json::json!({
                "$ref": "#/$defs/NoProject"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
        ])
}

pub fn issue_release<C>() -> acid_cat_core::Capability<C, IssueReleaseInput, IssueSummaryAnswer, FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound, IssueReleaseInput> {
    acid_cat_core::Capability::new("issue.release", "End a claim. Releasing an unclaimed issue changes nothing. An agent cannot release an issue assigned to the human (`HumanOnly`), nor another agent's claim before review (`Held`). On either refusal, `humanWords` and `confidence` work as in `issue.update` (at `high` the claim ends and the issue moves to the workflow's `release` status; at `medium` or `low`, nothing moves and `leftForHuman` is returned with a note). The holder or the human gives the claim back: the issue moves to the workflow's `release` status with no claim, keeps its assignee, and loses a landing that its bases held back. Another agent frees a claim in review (the workflow's `review` status or a later one before `merge`): the issue keeps its status, evidence, assignee and held landing, has no claim, and gains a note by that agent naming it, the former holder, the claim's branch and worktree, and the reason; freeing a claim before review on the human's words moves the issue to `release` (ending any held landing) and writes that note plus the human-words note. Like every move, it fails with `BaseNotMerged` when it would put the issue at the `merge` status or later while an issue it is stacked on is not merged. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.")
        .audience(["cli", "mcp", "socket", "web"])
        .input_schema::<IssueReleaseInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "confidence": {
                    "description": "`high` only when the words clearly authorize the move without interpretation; otherwise ask the human.",
                    "enum": [
                        "high",
                        "medium",
                        "low"
                    ],
                    "type": "string"
                },
                "humanWords": {
                    "description": "What the human said to you in this session about this issue, quoted. Needs `confidence`.",
                    "maxLength": 400,
                    "minLength": 1,
                    "pattern": "[^\\s\\u200B-\\u200D\\u2060\\uFEFF]",
                    "type": "string"
                },
                "issue": {
                    "$ref": "#/$defs/IssueId"
                },
                "reason": {
                    "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation.",
                    "maxLength": 500,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "issue"
            ],
            "title": "IssueReleaseInput",
            "type": "object"
        }))
        .output_schema::<IssueSummaryAnswer>(serde_json::json!({
            "$ref": "#/$defs/IssueSummaryAnswer"
        }))
        .failure_schemas::<FailureBaseNotMergedOrHeldOrHumanOnlyOrNotFound, &str>([
            ("BaseNotMerged", serde_json::json!({
                "$ref": "#/$defs/BaseNotMerged"
            })),
            ("Held", serde_json::json!({
                "$ref": "#/$defs/Held"
            })),
            ("HumanOnly", serde_json::json!({
                "$ref": "#/$defs/HumanOnly"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
        ])
}

pub fn issue_update<C>() -> acid_cat_core::Capability<C, IssueUpdateInput, IssueSummaryAnswer, FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus, IssueUpdateInput> {
    acid_cat_core::Capability::new("issue.update", "Change the given fields of an issue and leave the others; `clear` empties fields; `notes` adds a note. `revision` must be the issue's current one, else `Stale` and nothing changes: read it again. `status` takes any status of the project's workflow (`UnknownStatus` otherwise), and the history records who moved it. An agent cannot change the status or the assignee of an issue assigned to the human (`HumanOnly`). Where `HumanOnly` would refuse an agent, `humanWords` and `confidence` (how sure the agent is that the words decide it) pass it at `high`, and a note quotes the words; at `medium` or `low`, a call that would change the issue changes nothing but that note, and the answer has `leftForHuman`: a success, not to retry at `high`. Every other refusal keeps its place; elsewhere the two are ignored. Only the holder or the human can change the status of a claimed issue (`Held`). A move into the workflow's `merge` status or out of the started category ends the claim; any other move keeps it, and none starts one. A move into the `merge` status, or a later status that is not canceled, fails with `BaseNotMerged` while an issue it is stacked on is not merged. A `parent` that would make a cycle of waits fails with `Cycle`. An agent finishes its own work with `issue.finish`, which records evidence. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.")
        .audience(["cli", "mcp", "socket", "web", "webmcp"])
        .input_schema::<IssueUpdateInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "acceptance": {
                    "description": "Replaces the acceptance criteria.",
                    "maxLength": 20000,
                    "minLength": 1,
                    "pattern": "\\S",
                    "type": "string"
                },
                "assignee": {
                    "$ref": "#/$defs/Assignee"
                },
                "clear": {
                    "description": "Fields to empty. A field that the call also gives keeps the given value. Notes cannot be emptied.",
                    "items": {
                        "enum": [
                            "parent",
                            "assignee",
                            "milestone",
                            "due",
                            "description"
                        ],
                        "type": "string"
                    },
                    "maxItems": 8,
                    "type": "array"
                },
                "confidence": {
                    "description": "`high` only when the words clearly authorize the move without interpretation; otherwise ask the human.",
                    "enum": [
                        "high",
                        "medium",
                        "low"
                    ],
                    "type": "string"
                },
                "description": {
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "due": {
                    "$ref": "#/$defs/Date"
                },
                "humanWords": {
                    "description": "What the human said to you in this session about this issue, quoted. Needs `confidence`.",
                    "maxLength": 400,
                    "minLength": 1,
                    "pattern": "[^\\s\\u200B-\\u200D\\u2060\\uFEFF]",
                    "type": "string"
                },
                "issue": {
                    "$ref": "#/$defs/IssueId"
                },
                "labels": {
                    "description": "Replaces every label.",
                    "items": {
                        "$ref": "#/$defs/Label"
                    },
                    "maxItems": 20,
                    "type": "array"
                },
                "milestone": {
                    "maxLength": 64,
                    "minLength": 1,
                    "type": "string"
                },
                "notes": {
                    "description": "Adds a note, by the caller, after the earlier ones. It never changes or removes a note.",
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "order": {
                    "type": "number"
                },
                "parent": {
                    "$ref": "#/$defs/IssueId"
                },
                "priority": {
                    "$ref": "#/$defs/Priority"
                },
                "reason": {
                    "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation.",
                    "maxLength": 500,
                    "minLength": 1,
                    "type": "string"
                },
                "revision": {
                    "description": "The `revision` of the issue as the caller last read it.",
                    "minimum": 1,
                    "type": "integer"
                },
                "status": {
                    "$ref": "#/$defs/Status"
                },
                "title": {
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "issue",
                "revision"
            ],
            "title": "IssueUpdateInput",
            "type": "object"
        }))
        .output_schema::<IssueSummaryAnswer>(serde_json::json!({
            "$ref": "#/$defs/IssueSummaryAnswer"
        }))
        .failure_schemas::<FailureBaseNotMergedOrCycleOrHeldOrHumanOnlyOrNotFoundOrStaleOrUnknownStatus, &str>([
            ("BaseNotMerged", serde_json::json!({
                "$ref": "#/$defs/BaseNotMerged"
            })),
            ("Cycle", serde_json::json!({
                "$ref": "#/$defs/Cycle"
            })),
            ("Held", serde_json::json!({
                "$ref": "#/$defs/Held"
            })),
            ("HumanOnly", serde_json::json!({
                "$ref": "#/$defs/HumanOnly"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("Stale", serde_json::json!({
                "properties": {
                    "revision": {
                        "minimum": 1,
                        "type": "integer"
                    }
                },
                "required": [
                    "revision"
                ],
                "type": "object"
            })),
            ("UnknownStatus", serde_json::json!({
                "$ref": "#/$defs/UnknownStatus"
            })),
        ])
}

pub fn issues_finish<C>() -> acid_cat_core::Capability<C, IssuesFinishInput, IssuesFinishOutput, FailureNotFinished, IssuesFinishInput> {
    acid_cat_core::Capability::new("issues.finish", "`issue.finish` on each issue of `issue`, in order, with the same evidence, in one database commit with the operation `issue.finish`. All or nothing: when `issue.finish` would fail on one issue, nothing changes and the call fails with `NotFinished`, naming that issue and giving its failure. It takes no `humanWords`: the human's words settle one issue, through `issue.finish` (`quadratique issue finish`; the short `finish` is this capability, even for one issue). One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the issue to know.")
        .audience(["cli", "socket"])
        .input_schema::<IssuesFinishInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "evidence": {
                    "description": "What was checked, and how: commands, results, links.",
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "issue": {
                    "description": "The issues to finish: give the flag once per issue.",
                    "items": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "maxItems": 50,
                    "minItems": 1,
                    "type": "array"
                }
            },
            "required": [
                "issue",
                "evidence"
            ],
            "title": "IssuesFinishInput",
            "type": "object"
        }))
        .output_schema::<IssuesFinishOutput>(serde_json::json!({
            "properties": {
                "items": {
                    "description": "The issues as the call left them, in the order given.",
                    "items": {
                        "$ref": "#/$defs/IssueSummary"
                    },
                    "maxItems": 50,
                    "type": "array"
                }
            },
            "required": [
                "items"
            ],
            "title": "IssuesFinishAnswer",
            "type": "object"
        }))
        .failure_schemas::<FailureNotFinished, &str>([
            ("NotFinished", serde_json::json!({
                "properties": {
                    "failure": {
                        "description": "The failure of `issue.finish` on that issue, with its `_tag`.",
                        "oneOf": [
                            {
                                "allOf": [
                                    {
                                        "$ref": "#/$defs/NotFound"
                                    },
                                    {
                                        "properties": {
                                            "_tag": {
                                                "const": "NotFound"
                                            }
                                        },
                                        "required": [
                                            "_tag"
                                        ]
                                    }
                                ]
                            },
                            {
                                "allOf": [
                                    {
                                        "$ref": "#/$defs/Held"
                                    },
                                    {
                                        "properties": {
                                            "_tag": {
                                                "const": "Held"
                                            }
                                        },
                                        "required": [
                                            "_tag"
                                        ]
                                    }
                                ]
                            },
                            {
                                "allOf": [
                                    {
                                        "$ref": "#/$defs/HumanOnly"
                                    },
                                    {
                                        "properties": {
                                            "_tag": {
                                                "const": "HumanOnly"
                                            }
                                        },
                                        "required": [
                                            "_tag"
                                        ]
                                    }
                                ]
                            },
                            {
                                "allOf": [
                                    {
                                        "$ref": "#/$defs/BaseNotMerged"
                                    },
                                    {
                                        "properties": {
                                            "_tag": {
                                                "const": "BaseNotMerged"
                                            }
                                        },
                                        "required": [
                                            "_tag"
                                        ]
                                    }
                                ]
                            },
                            {
                                "allOf": [
                                    {
                                        "$ref": "#/$defs/NotClaimed"
                                    },
                                    {
                                        "properties": {
                                            "_tag": {
                                                "const": "NotClaimed"
                                            }
                                        },
                                        "required": [
                                            "_tag"
                                        ]
                                    }
                                ]
                            },
                            {
                                "allOf": [
                                    {
                                        "$ref": "#/$defs/Resolved"
                                    },
                                    {
                                        "properties": {
                                            "_tag": {
                                                "const": "Resolved"
                                            }
                                        },
                                        "required": [
                                            "_tag"
                                        ]
                                    }
                                ]
                            }
                        ]
                    },
                    "issue": {
                        "$ref": "#/$defs/IssueId"
                    }
                },
                "required": [
                    "issue",
                    "failure"
                ],
                "type": "object"
            })),
        ])
}

pub fn mcp_serve<C>() -> acid_cat_core::Capability<C, (), (), acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("mcp.serve", "Serve the MCP tools of agents over standard input and output, as a client of the server.")
        .audience(["cli"])
}

pub fn notification_create<C>() -> acid_cat_core::Capability<C, NotificationCreateInput, NotificationSink, FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFoundOrTooManySinks, NotificationCreateInput> {
    acid_cat_core::Capability::new("notification.create", "Create an outgoing notification sink for this hosted workspace. Hosted admin only. Destination URLs must be public HTTPS endpoints on port 443 (no HTTP, IP literals, loopback, private ranges, credentials, or fragments; Discord format requires a Discord webhook URL). At most 20 sinks per workspace (`TooManySinks`).")
        .audience(["cli", "socket"])
        .input_schema::<NotificationCreateInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "enabled": {
                    "default": true,
                    "description": "Whether delivery to this sink is enabled. Default: true.",
                    "type": "boolean"
                },
                "events": {
                    "description": "Events that trigger this sink. Default: all four high-signal events.",
                    "items": {
                        "$ref": "#/$defs/NotificationEvent"
                    },
                    "maxItems": 4,
                    "minItems": 1,
                    "type": "array"
                },
                "format": {
                    "$ref": "#/$defs/NotificationFormat"
                },
                "name": {
                    "$ref": "#/$defs/NotificationSinkName"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "secret": {
                    "description": "Optional HMAC-SHA256 signing secret sent as `X-Quadratique-Signature-256` (write-only).",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                },
                "url": {
                    "description": "Public HTTPS destination URL (write-only; never returned after creation).",
                    "maxLength": 2048,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "name",
                "url"
            ],
            "title": "NotificationCreateInput",
            "type": "object"
        }))
        .output_schema::<NotificationSink>(serde_json::json!({
            "$ref": "#/$defs/NotificationSink"
        }))
        .failure_schemas::<FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFoundOrTooManySinks, &str>([
            ("AdminOnly", serde_json::json!({
                "$ref": "#/$defs/AdminOnly"
            })),
            ("InvalidWebhookUrl", serde_json::json!({
                "properties": {
                    "reason": {
                        "maxLength": 500,
                        "minLength": 1,
                        "type": "string"
                    }
                },
                "required": [
                    "reason"
                ],
                "type": "object"
            })),
            ("NameTaken", serde_json::json!({
                "properties": {
                    "name": {
                        "$ref": "#/$defs/NotificationSinkName"
                    }
                },
                "required": [
                    "name"
                ],
                "type": "object"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("TooManySinks", serde_json::json!({
                "properties": {
                    "most": {
                        "const": 20,
                        "type": "integer"
                    }
                },
                "required": [
                    "most"
                ],
                "type": "object"
            })),
        ])
}

pub fn notification_delete<C>() -> acid_cat_core::Capability<C, NotificationDeleteInput, NotificationDeleteOutput, FailureAdminOnlyOrNotFound, NotificationDeleteInput> {
    acid_cat_core::Capability::new("notification.delete", "Delete a configured outgoing notification sink immediately, removing its URL and secret from the workspace store. Hosted admin only.")
        .audience(["cli", "socket"])
        .input_schema::<NotificationDeleteInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "id": {
                    "$ref": "#/$defs/NotificationSinkId"
                }
            },
            "required": [
                "id"
            ],
            "title": "NotificationDeleteInput",
            "type": "object"
        }))
        .output_schema::<NotificationDeleteOutput>(serde_json::json!({
            "properties": {
                "deleted": {
                    "type": "boolean"
                },
                "id": {
                    "$ref": "#/$defs/NotificationSinkId"
                }
            },
            "required": [
                "id",
                "deleted"
            ],
            "title": "NotificationDeleted",
            "type": "object"
        }))
        .failure_schemas::<FailureAdminOnlyOrNotFound, &str>([
            ("AdminOnly", serde_json::json!({
                "$ref": "#/$defs/AdminOnly"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
        ])
}

pub fn notification_list<C>() -> acid_cat_core::Capability<C, (), NotificationListOutput, FailureAdminOnly, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("notification.list", "List configured outgoing notification sinks for this hosted workspace. Hosted admin only. Destination URL paths, queries, and signing secrets are write-only and redacted to `urlHost` and `hasSecret`. Changes nothing.")
        .read_only()
        .audience(["cli", "socket"])
        .output_schema::<NotificationListOutput>(serde_json::json!({
            "properties": {
                "items": {
                    "description": "Configured notification sinks, ordered by name.",
                    "items": {
                        "$ref": "#/$defs/NotificationSink"
                    },
                    "maxItems": 20,
                    "type": "array"
                }
            },
            "required": [
                "items"
            ],
            "title": "NotificationList",
            "type": "object"
        }))
        .failure_schemas::<FailureAdminOnly, &str>([
            ("AdminOnly", serde_json::json!({
                "$ref": "#/$defs/AdminOnly"
            })),
        ])
}

pub fn notification_test<C>() -> acid_cat_core::Capability<C, NotificationTestInput, NotificationTestOutput, FailureAdminOnlyOrNotFound, NotificationTestInput> {
    acid_cat_core::Capability::new("notification.test", "Send a fixed synthetic test notification to a configured sink through the normal formatter and SSRF-hardened delivery policy. Hosted admin only. Answers only `delivered` and the HTTP `status` (never response bodies or transport diagnostics).")
        .audience(["cli", "socket"])
        .input_schema::<NotificationTestInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "id": {
                    "$ref": "#/$defs/NotificationSinkId"
                }
            },
            "required": [
                "id"
            ],
            "title": "NotificationTestInput",
            "type": "object"
        }))
        .output_schema::<NotificationTestOutput>(serde_json::json!({
            "properties": {
                "delivered": {
                    "type": "boolean"
                },
                "id": {
                    "$ref": "#/$defs/NotificationSinkId"
                },
                "status": {
                    "description": "HTTP response status returned by the destination, when a response was received.",
                    "maximum": 599,
                    "minimum": 100,
                    "type": "integer"
                }
            },
            "required": [
                "id",
                "delivered"
            ],
            "title": "NotificationTestResult",
            "type": "object"
        }))
        .failure_schemas::<FailureAdminOnlyOrNotFound, &str>([
            ("AdminOnly", serde_json::json!({
                "$ref": "#/$defs/AdminOnly"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
        ])
}

pub fn notification_update<C>() -> acid_cat_core::Capability<C, NotificationUpdateInput, NotificationSink, FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFound, NotificationUpdateInput> {
    acid_cat_core::Capability::new("notification.update", "Update an existing outgoing notification sink. Hosted admin only. Omitted `url` or `secret` keeps the stored value; pass `clearSecret: true` to remove the signing secret, or `clearProject: true` to clear project scoping.")
        .audience(["cli", "socket"])
        .input_schema::<NotificationUpdateInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "clearProject": {
                    "default": false,
                    "description": "Remove project scoping so the sink receives events from all projects.",
                    "type": "boolean"
                },
                "clearSecret": {
                    "default": false,
                    "description": "Remove the stored signing secret.",
                    "type": "boolean"
                },
                "enabled": {
                    "description": "Enable or pause delivery to this sink.",
                    "type": "boolean"
                },
                "events": {
                    "description": "Replacement set of events that trigger this sink.",
                    "items": {
                        "$ref": "#/$defs/NotificationEvent"
                    },
                    "maxItems": 4,
                    "minItems": 1,
                    "type": "array"
                },
                "format": {
                    "$ref": "#/$defs/NotificationFormat"
                },
                "id": {
                    "$ref": "#/$defs/NotificationSinkId"
                },
                "name": {
                    "$ref": "#/$defs/NotificationSinkName"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "secret": {
                    "description": "Replacement HMAC-SHA256 signing secret (write-only).",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                },
                "url": {
                    "description": "Replacement public HTTPS destination URL (write-only).",
                    "maxLength": 2048,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "id"
            ],
            "title": "NotificationUpdateInput",
            "type": "object"
        }))
        .output_schema::<NotificationSink>(serde_json::json!({
            "$ref": "#/$defs/NotificationSink"
        }))
        .failure_schemas::<FailureAdminOnlyOrInvalidWebhookUrlOrNameTakenOrNotFound, &str>([
            ("AdminOnly", serde_json::json!({
                "$ref": "#/$defs/AdminOnly"
            })),
            ("InvalidWebhookUrl", serde_json::json!({
                "properties": {
                    "reason": {
                        "maxLength": 500,
                        "minLength": 1,
                        "type": "string"
                    }
                },
                "required": [
                    "reason"
                ],
                "type": "object"
            })),
            ("NameTaken", serde_json::json!({
                "properties": {
                    "name": {
                        "$ref": "#/$defs/NotificationSinkName"
                    }
                },
                "required": [
                    "name"
                ],
                "type": "object"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
        ])
}

pub fn program_upgrade<C>() -> acid_cat_core::Capability<C, ProgramUpgradeInput, ProgramUpgradeOutput, acid_cat_core::NoFailure, ProgramUpgradeInput> {
    acid_cat_core::Capability::new("program.upgrade", "Install the latest release of Quadratique over this binary. Finds the latest release with the GitHub API, downloads this platform's archive from github.com, checks it against the SHA-256 that the API gives for it, runs the new binary with --version in an empty environment, renames it over this one, and stops the server of this home if it ran the replaced file: before the rename it reads, on the home's socket, the server's generation, the file it runs and its flags, and after it asks that generation to stop. It starts no server: its warning gives the server.start command with the same flags, or says to restart the unit that ran it in the foreground. A server that runs another file is left running. Any failure before the rename leaves this binary in place. It refuses a binary inside a git working tree, an install folder that other accounts can write, a store that the release cannot open, and to run as root. When mise or cargo installed this binary, it replaces nothing and gives that manager's command. It never downgrades unless given `allow-downgrade`. Then it reads the main checkout of each project's repository, as init --dry-run does, and lists the repositories whose skill is older than the new build, with the command to run in each, and the skill files a person changed, with the command that prints the new text to merge into them. It writes into no repository. Neither `check` nor `skills` starts a server: the home's server lists the projects when it runs; otherwise the command reads the store file once, read-only.")
        .audience(["cli"])
        .input_schema::<ProgramUpgradeInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "allow-downgrade": {
                    "description": "Install the latest release also when it is older than this build.",
                    "type": "boolean"
                },
                "check": {
                    "description": "Say the installed and the latest version and list the repositories, changing nothing.",
                    "type": "boolean"
                },
                "skills": {
                    "description": "Only list the repositories, for this build, without the network. Not with `check` or `allow-downgrade`.",
                    "type": "boolean"
                }
            },
            "title": "ProgramUpgradeInput",
            "type": "object"
        }))
        .output_schema::<ProgramUpgradeOutput>(serde_json::json!({
            "title": "ProgramUpgrade",
            "type": "object"
        }))
}

pub fn project_create<C>() -> acid_cat_core::Capability<C, ProjectCreateInput, ProjectWriteResult, FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound, ProjectCreateInput> {
    acid_cat_core::Capability::new("project.create", "Create a project with the default workflow. When the caller is in a git repository, bind that repository and its canonical remote to it; when `remote` names another remote, bind only that remote (`RepositoryBound` when another project already holds it, `InvalidRemote` when `remote` is not a supported Git remote). With `noRemote`, bind neither, for a project with no git repository. `KeyReserved` when a project holds the key as its current or old key; with `dangerously-take-key`, the human takes the key from that project (an agent gets `HumanOnly`; refused with `ClaimsHeld` while the losing project holds claims). Writes nothing into the repository. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the project with `project.list` to know.")
        .audience(["cli", "socket", "web"])
        .input_schema::<ProjectCreateInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "dangerously-take-key": {
                    "default": false,
                    "description": "Human only. Take the key from a project that currently holds or reserves it; refused with `ClaimsHeld` while the losing project holds a claim.",
                    "type": "boolean"
                },
                "defaultBranch": {
                    "description": "The branch whose commits are merged work. Default: the repository's `origin/HEAD`, else the branch checked out in its main worktree, else `main`.",
                    "maxLength": 255,
                    "minLength": 1,
                    "type": "string"
                },
                "extra": {
                    "$ref": "#/$defs/Extra"
                },
                "key": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "name": {
                    "maxLength": 100,
                    "minLength": 1,
                    "type": "string"
                },
                "noRemote": {
                    "default": false,
                    "description": "Bind no git repository and no remote, even when the caller is in one. With `remote` too, the call fails with `invalid-input`.",
                    "type": "boolean"
                },
                "remote": {
                    "description": "Canonical repository remote URL. When it differs from the working copy's remote, the working copy's repository is not auto-bound.",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "key",
                "name"
            ],
            "title": "ProjectCreateInput",
            "type": "object"
        }))
        .output_schema::<ProjectWriteResult>(serde_json::json!({
            "$ref": "#/$defs/ProjectWriteResult"
        }))
        .failure_schemas::<FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrKeyReservedOrRepositoryBound, &str>([
            ("ClaimsHeld", serde_json::json!({
                "$ref": "#/$defs/ClaimsHeld"
            })),
            ("HumanOnly", serde_json::json!({
                "$ref": "#/$defs/HumanOnly"
            })),
            ("InvalidRemote", serde_json::json!({
                "$ref": "#/$defs/InvalidRemote"
            })),
            ("KeyReserved", serde_json::json!({
                "$ref": "#/$defs/KeyReserved"
            })),
            ("RepositoryBound", serde_json::json!({
                "$ref": "#/$defs/RepositoryBound"
            })),
        ])
}

pub fn project_list<C>() -> acid_cat_core::Capability<C, (), ProjectListOutput, acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("project.list", "List every project, with its repository and workflow. Changes nothing.")
        .read_only()
        .audience(["cli", "socket", "web"])
        .output_schema::<ProjectListOutput>(serde_json::json!({
            "properties": {
                "items": {
                    "items": {
                        "$ref": "#/$defs/Project"
                    },
                    "type": "array"
                }
            },
            "required": [
                "items"
            ],
            "title": "ProjectList",
            "type": "object"
        }))
}

pub fn project_rebind<C>() -> acid_cat_core::Capability<C, ProjectRebindInput, Project, FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound, ProjectRebindInput> {
    acid_cat_core::Capability::new("project.rebind", "Rebind a project to the caller's current git repository and canonical remote (or an explicit `--remote`), preserving `projects.bound_since` so existing claims and landings remain attributed.")
        .audience(["cli"])
        .input_schema::<ProjectRebindInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "reason": {
                    "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation.",
                    "maxLength": 500,
                    "minLength": 1,
                    "type": "string"
                },
                "remote": {
                    "description": "Canonical or raw Git remote URL override (default: detected from the repository).",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "project"
            ],
            "title": "ProjectRebindInput",
            "type": "object"
        }))
        .output_schema::<Project>(serde_json::json!({
            "$ref": "#/$defs/Project"
        }))
        .failure_schemas::<FailureClaimsHeldOrHumanOnlyOrInvalidRemoteOrNoWorkingCopyOrNotFoundOrRepositoryBound, &str>([
            ("ClaimsHeld", serde_json::json!({
                "$ref": "#/$defs/ClaimsHeld"
            })),
            ("HumanOnly", serde_json::json!({
                "$ref": "#/$defs/HumanOnly"
            })),
            ("InvalidRemote", serde_json::json!({
                "$ref": "#/$defs/InvalidRemote"
            })),
            ("NoWorkingCopy", serde_json::json!({
                "$ref": "#/$defs/NoWorkingCopy"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("RepositoryBound", serde_json::json!({
                "$ref": "#/$defs/RepositoryBound"
            })),
        ])
}

pub fn project_rename<C>() -> acid_cat_core::Capability<C, ProjectRenameInput, ProjectWriteResult, FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound, ProjectRenameInput> {
    acid_cat_core::Capability::new("project.rename", "Rename a project's key so every issue id displays the new prefix, keeping the old key reserved for lookups and refs. Only the human (`HumanOnly`), and refused while issues of the project hold a claim (`ClaimsHeld`). `KeyReserved` when another project holds the new key as its current or old key; with `dangerously-take-key`, take the key from that project (refused with `ClaimsHeld` while the losing project holds claims). Writes nothing into the repository. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the project with `project.list` to know.")
        .audience(["cli", "socket", "web"])
        .input_schema::<ProjectRenameInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "dangerously-take-key": {
                    "default": false,
                    "description": "Human only. Take the key from another project that currently holds or reserves it; refused with `ClaimsHeld` while the losing project holds a claim.",
                    "type": "boolean"
                },
                "key": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "reason": {
                    "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation.",
                    "maxLength": 500,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "project",
                "key"
            ],
            "title": "ProjectRenameInput",
            "type": "object"
        }))
        .output_schema::<ProjectWriteResult>(serde_json::json!({
            "$ref": "#/$defs/ProjectWriteResult"
        }))
        .failure_schemas::<FailureClaimsHeldOrHumanOnlyOrKeyReservedOrNotFound, &str>([
            ("ClaimsHeld", serde_json::json!({
                "$ref": "#/$defs/ClaimsHeld"
            })),
            ("HumanOnly", serde_json::json!({
                "$ref": "#/$defs/HumanOnly"
            })),
            ("KeyReserved", serde_json::json!({
                "$ref": "#/$defs/KeyReserved"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
        ])
}

pub fn project_update<C>() -> acid_cat_core::Capability<C, ProjectUpdateInput, Project, FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse, ProjectUpdateInput> {
    acid_cat_core::Capability::new("project.update", "Change a project: the given members, and leave the others. Only the human (`HumanOnly`). With `bindRepository`, the git repository of the caller's working directory replaces the one the project had (`NoWorkingCopy` when the caller has no working directory in a git repository; `RepositoryBound` when another project has it). With `remote`, set or update the canonical repository remote URL (`InvalidRemote` when malformed; `RepositoryBound` when another project has it). With `preserveBoundSince`, keep existing `projects.bound_since` during rebind so prior claims and landings stay attributed. A new repository (unless binding an initial canonical remote without changing repository or default branch), changed existing remote, or new `defaultBranch` is refused while issues of the project hold a claim (`ClaimsHeld`). A new `workflow` is refused with `DuplicateStatus` or `InvalidMove` when it breaks a rule of `Workflow`, and with `StatusInUse` when issues are in a status that it drops or puts in another category: move those issues first. A new `workflow` is also refused with `MergedBeforeBase` when, under it, an issue would be at the `merge` status or later while an issue it is stacked on is not merged; a held landing whose bases all count as merged under it moves its issue to the `merge` status in the same write. Writes nothing into the repository. One database commit per capability call that changes something; its author is the caller. A cancelled call can still be committed: read the project with `project.list` to know.")
        .audience(["cli", "socket", "web"])
        .input_schema::<ProjectUpdateInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "bindRepository": {
                    "default": false,
                    "description": "Bind the git repository of the caller's working directory to the project.",
                    "type": "boolean"
                },
                "defaultBranch": {
                    "description": "The branch whose commits are merged work.",
                    "maxLength": 255,
                    "minLength": 1,
                    "type": "string"
                },
                "extra": {
                    "$ref": "#/$defs/Extra",
                    "description": "Replaces every extra field; `{}` empties them."
                },
                "name": {
                    "maxLength": 100,
                    "minLength": 1,
                    "type": "string"
                },
                "preserveBoundSince": {
                    "default": false,
                    "description": "Preserve projects.bound_since when rebinding a repository or remote so existing claims and landings stay attributed.",
                    "type": "boolean"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "reason": {
                    "description": "Why the change is made, in free text. It goes in the message of the database commit, after the operation.",
                    "maxLength": 500,
                    "minLength": 1,
                    "type": "string"
                },
                "remote": {
                    "description": "Set or update the canonical repository remote URL.",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                },
                "workflow": {
                    "$ref": "#/$defs/Workflow"
                }
            },
            "required": [
                "project"
            ],
            "title": "ProjectUpdateInput",
            "type": "object"
        }))
        .output_schema::<Project>(serde_json::json!({
            "$ref": "#/$defs/Project"
        }))
        .failure_schemas::<FailureClaimsHeldOrDuplicateStatusOrHumanOnlyOrInvalidMoveOrInvalidRemoteOrMergedBeforeBaseOrNoWorkingCopyOrNotFoundOrRepositoryBoundOrStatusInUse, &str>([
            ("ClaimsHeld", serde_json::json!({
                "$ref": "#/$defs/ClaimsHeld"
            })),
            ("DuplicateStatus", serde_json::json!({
                "properties": {
                    "status": {
                        "$ref": "#/$defs/Status"
                    }
                },
                "required": [
                    "status"
                ],
                "type": "object"
            })),
            ("HumanOnly", serde_json::json!({
                "$ref": "#/$defs/HumanOnly"
            })),
            ("InvalidMove", serde_json::json!({
                "properties": {
                    "move": {
                        "$ref": "#/$defs/Move"
                    },
                    "problem": {
                        "description": "`missing`: `status` is not in `statuses`. `category`: `status` is of another category than the move requires. `merge`: `move` is `claim` or `review`, and `status` is the `merge` status. `order`: `move` is `checks`, and `status` is not after the `merge` status, or the workflow has no `merge` move.",
                        "enum": [
                            "missing",
                            "category",
                            "merge",
                            "order"
                        ],
                        "type": "string"
                    },
                    "status": {
                        "$ref": "#/$defs/Status"
                    }
                },
                "required": [
                    "move",
                    "status",
                    "problem"
                ],
                "type": "object"
            })),
            ("InvalidRemote", serde_json::json!({
                "$ref": "#/$defs/InvalidRemote"
            })),
            ("MergedBeforeBase", serde_json::json!({
                "$ref": "#/$defs/MergedBeforeBase"
            })),
            ("NoWorkingCopy", serde_json::json!({
                "$ref": "#/$defs/NoWorkingCopy"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("RepositoryBound", serde_json::json!({
                "$ref": "#/$defs/RepositoryBound"
            })),
            ("StatusInUse", serde_json::json!({
                "properties": {
                    "issues": {
                        "items": {
                            "$ref": "#/$defs/IssueId"
                        },
                        "type": "array"
                    },
                    "statuses": {
                        "description": "The statuses that issues are in and that the new workflow drops or puts in another category.",
                        "items": {
                            "$ref": "#/$defs/Status"
                        },
                        "maxItems": 20,
                        "type": "array"
                    }
                },
                "required": [
                    "statuses",
                    "issues"
                ],
                "type": "object"
            })),
        ])
}

pub fn server_pair<C>() -> acid_cat_core::Capability<C, (), ServerPairOutput, FailureNoUi, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("server.pair", "A one-time link that lets one more browser into the web app (`link`, valid 60 seconds and once), with the address of the web app (`url`): the proxy origin when the server has one. When there is a desktop, it hands the opener (xdg-open, or open on macOS) a file only this account can read, which sends the browser to the link; `opened: true` means only that the opener ran and exited without an error. A browser that was let in keeps its token across restarts until server.sign-out. `NoUi` when the server runs without the web app. Starts no server.")
        .audience(["cli"])
        .output_schema::<ServerPairOutput>(serde_json::json!({
            "title": "ServerPaired",
            "type": "object"
        }))
        .failure_schemas::<FailureNoUi, &str>([
            ("NoUi", serde_json::json!({
                "properties": {
                    "message": {
                        "description": "What to do: run server.stop, then server.start with `ui`.",
                        "type": "string"
                    }
                },
                "required": [
                    "message"
                ],
                "type": "object"
            })),
        ])
}

pub fn server_sign_out<C>() -> acid_cat_core::Capability<C, (), ServerSignOutOutput, acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("server.sign-out", "A new token for the web app, which signs every browser out; server.pair lets one in again. Starts no server.")
        .audience(["cli"])
        .output_schema::<ServerSignOutOutput>(serde_json::json!({
            "title": "ServerSignedOut",
            "type": "object"
        }))
}

pub fn server_start<C>() -> acid_cat_core::Capability<C, ServerStartInput, ServerStartOutput, FailureAlreadyRunningOrPortInUseOrRunsWithOtherSettings, ServerStartInput> {
    acid_cat_core::Capability::new("server.start", "Start the server of this home, the only way to start it: no other command or tool starts one. Its flags are its settings, and nothing is saved. In the background by default: the answer comes once the server serves, with `started: true` and its `pid`. Without `ui`, it listens on no TCP port, and agents and commands reach it on the socket in its data folder. With `ui`, it also serves the web app on 127.0.0.1:<ui> from its start, gives a one-time link that lets a browser in (`link`, valid 60 seconds and once) and opens it when there is a desktop (`opened`). A server that runs already with the same flags is fine: `started: false`, and no link (server.pair gives one). Without any flag, any server that runs is fine. With other flags it is refused with `RunsWithOtherSettings`: run server.stop first. A port that another program holds is `PortInUse`. Agents that are told that no server runs call this with no input.")
        .audience(["cli", "mcp"])
        .input_schema::<ServerStartInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "foreground": {
                    "description": "Run the server in this process until SIGINT or SIGTERM, for systemd or launchd. Refused with `AlreadyRunning` while a server runs. Never pass it as an agent.",
                    "type": "boolean"
                },
                "origin": {
                    "description": "The address a browser uses to reach the web app through a reverse proxy, such as http://quadratique.localhost: http or https, a host, and a port when it is not the scheme's own. The web app then also answers there, and its links use it. Any name works; the browser's token protects the data. Only with `ui`.",
                    "maxLength": 300,
                    "minLength": 1,
                    "type": "string"
                },
                "ui": {
                    "description": "Serve the web app on this port of 127.0.0.1, which a reverse proxy can target; 0 lets the system choose. Without it, no TCP port.",
                    "maximum": 65535,
                    "minimum": 0,
                    "type": "integer"
                }
            },
            "title": "ServerStartInput",
            "type": "object"
        }))
        .output_schema::<ServerStartOutput>(serde_json::json!({
            "title": "ServerStarted",
            "type": "object"
        }))
        .failure_schemas::<FailureAlreadyRunningOrPortInUseOrRunsWithOtherSettings, &str>([
            ("AlreadyRunning", serde_json::json!({
                "properties": {
                    "message": {
                        "description": "What to do: run server.stop, then start again.",
                        "type": "string"
                    },
                    "pid": {
                        "type": "integer"
                    }
                },
                "required": [
                    "pid",
                    "message"
                ],
                "type": "object"
            })),
            ("PortInUse", serde_json::json!({
                "properties": {
                    "message": {
                        "description": "What to do: give another port, or stop the program that holds it.",
                        "type": "string"
                    },
                    "port": {
                        "type": "integer"
                    }
                },
                "required": [
                    "port",
                    "message"
                ],
                "type": "object"
            })),
            ("RunsWithOtherSettings", serde_json::json!({
                "properties": {
                    "message": {
                        "description": "What to do: run server.stop, then start again.",
                        "type": "string"
                    },
                    "origin": {
                        "description": "The proxy origin of the server that runs, when it has one.",
                        "maxLength": 300,
                        "minLength": 1,
                        "type": "string"
                    },
                    "pid": {
                        "type": "integer"
                    },
                    "ui": {
                        "description": "The port of the web app of the server that runs, when it has one.",
                        "type": "integer"
                    }
                },
                "required": [
                    "pid",
                    "message"
                ],
                "type": "object"
            })),
        ])
}

pub fn server_status<C>() -> acid_cat_core::Capability<C, (), ServerStatusOutput, acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("server.status", "Whether the server of this home runs, with its `pid`, the port of its web app (`ui`), its proxy origin (`origin`), the address to open its web app at (`web`: the proxy origin when it has one, else `http://127.0.0.1:<ui>/`) and its log. Starts no server.")
        .read_only()
        .audience(["cli"])
        .output_schema::<ServerStatusOutput>(serde_json::json!({
            "title": "ServerStatus",
            "type": "object"
        }))
}

pub fn server_stop<C>() -> acid_cat_core::Capability<C, (), ServerStopOutput, acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("server.stop", "Stop the server of this home: ask it on the socket, and never signal it.")
        .audience(["cli"])
        .output_schema::<ServerStopOutput>(serde_json::json!({
            "title": "ServerStopped",
            "type": "object"
        }))
}

pub fn session_list<C>() -> acid_cat_core::Capability<C, (), SessionListOutput, acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("session.list", "List active hosted browser sessions belonging to the authenticated caller.")
        .read_only()
        .audience(["cli", "socket", "web"])
        .output_schema::<SessionListOutput>(serde_json::json!({
            "properties": {
                "items": {
                    "description": "Active browser sessions for the authenticated user, newest first.",
                    "items": {
                        "$ref": "#/$defs/AuthSession"
                    },
                    "type": "array"
                }
            },
            "required": [
                "items"
            ],
            "title": "SessionList",
            "type": "object"
        }))
}

pub fn session_revoke<C>() -> acid_cat_core::Capability<C, SessionRevokeInput, SessionRevokeOutput, FailureNotFound, SessionRevokeInput> {
    acid_cat_core::Capability::new("session.revoke", "Revoke an active hosted browser session belonging to the authenticated caller (or any session for an admin) and immediately close live streams tied to it.")
        .audience(["cli", "socket", "web"])
        .input_schema::<SessionRevokeInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "session": {
                    "$ref": "#/$defs/SessionId"
                }
            },
            "required": [
                "session"
            ],
            "title": "SessionRevokeInput",
            "type": "object"
        }))
        .output_schema::<SessionRevokeOutput>(serde_json::json!({
            "properties": {
                "revoked": {
                    "type": "boolean"
                },
                "session": {
                    "$ref": "#/$defs/SessionId"
                }
            },
            "required": [
                "session",
                "revoked"
            ],
            "title": "SessionRevoked",
            "type": "object"
        }))
        .failure_schemas::<FailureNotFound, &str>([
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
        ])
}

pub fn token_create<C>() -> acid_cat_core::Capability<C, TokenCreateInput, TokenCreateOutput, FailureFileExistsOrInDataFolderOrLabelTakenOrNotAbsolute, TokenCreateInput> {
    acid_cat_core::Capability::new("token.create", "Create an agent token. The server writes its value, `qdt_` and 32 random bytes in base64url, to a new file at `file` with mode 0600, and keeps only its SHA-256, with the label and the date, in `credentials.json` beside the database. The value is in no answer, output or log. `NotAbsolute` when `file` is a relative path; `InDataFolder` when its folder, with symbolic links resolved, is the server's data folder; `FileExists` when something is at `file`, which stays untouched; `LabelTaken` when a token has the label. No backend accepts a token yet.")
        .audience(["cli", "socket"])
        .input_schema::<TokenCreateInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "file": {
                    "description": "The absolute path of a file that does not exist yet, outside the server's data folder. The value is written there and nowhere else.",
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                },
                "label": {
                    "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.",
                    "maxLength": 32,
                    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                    "type": "string"
                }
            },
            "required": [
                "label",
                "file"
            ],
            "title": "TokenCreateInput",
            "type": "object"
        }))
        .output_schema::<TokenCreateOutput>(serde_json::json!({
            "properties": {
                "file": {
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                },
                "label": {
                    "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.",
                    "maxLength": 32,
                    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                    "type": "string"
                }
            },
            "required": [
                "label",
                "file"
            ],
            "title": "TokenCreated",
            "type": "object"
        }))
        .failure_schemas::<FailureFileExistsOrInDataFolderOrLabelTakenOrNotAbsolute, &str>([
            ("FileExists", serde_json::json!({
                "properties": {
                    "file": {
                        "maxLength": 4096,
                        "minLength": 1,
                        "type": "string"
                    }
                },
                "required": [
                    "file"
                ],
                "type": "object"
            })),
            ("InDataFolder", serde_json::json!({
                "properties": {
                    "file": {
                        "maxLength": 4096,
                        "minLength": 1,
                        "type": "string"
                    }
                },
                "required": [
                    "file"
                ],
                "type": "object"
            })),
            ("LabelTaken", serde_json::json!({
                "properties": {
                    "label": {
                        "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.",
                        "maxLength": 32,
                        "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                        "type": "string"
                    }
                },
                "required": [
                    "label"
                ],
                "type": "object"
            })),
            ("NotAbsolute", serde_json::json!({
                "properties": {
                    "file": {
                        "maxLength": 4096,
                        "minLength": 1,
                        "type": "string"
                    }
                },
                "required": [
                    "file"
                ],
                "type": "object"
            })),
        ])
}

pub fn token_list<C>() -> acid_cat_core::Capability<C, (), TokenListOutput, acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("token.list", "List the agent tokens: each one's label and the moment it was created. No value and no verifier. Changes nothing.")
        .read_only()
        .audience(["cli", "socket"])
        .output_schema::<TokenListOutput>(serde_json::json!({
            "properties": {
                "items": {
                    "description": "The tokens, oldest first.",
                    "items": {
                        "properties": {
                            "created": {
                                "$ref": "#/$defs/Time"
                            },
                            "label": {
                                "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.",
                                "maxLength": 32,
                                "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                                "type": "string"
                            }
                        },
                        "required": [
                            "label",
                            "created"
                        ],
                        "title": "Token",
                        "type": "object"
                    },
                    "type": "array"
                }
            },
            "required": [
                "items"
            ],
            "title": "TokenList",
            "type": "object"
        }))
}

pub fn token_revoke<C>() -> acid_cat_core::Capability<C, TokenRevokeInput, TokenRevokeOutput, acid_cat_core::NoFailure, TokenRevokeInput> {
    acid_cat_core::Capability::new("token.revoke", "Revoke the agent token with the label: its verifier leaves `credentials.json` and the server's memory before the answer. `revoked` is false when no token had the label, and then nothing changed. The file that holds the value stays: delete it yourself.")
        .audience(["cli", "socket"])
        .input_schema::<TokenRevokeInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "label": {
                    "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.",
                    "maxLength": 32,
                    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                    "type": "string"
                }
            },
            "required": [
                "label"
            ],
            "title": "TokenRevokeInput",
            "type": "object"
        }))
        .output_schema::<TokenRevokeOutput>(serde_json::json!({
            "properties": {
                "label": {
                    "description": "The name of the agent that the token stands for: lowercase letters, digits and single hyphens, as a role. Unique among the tokens, and never the name of one of the server's own actors (`quadratique`, `agent`, `browser`, `human`), else `LabelTaken`.",
                    "maxLength": 32,
                    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                    "type": "string"
                },
                "revoked": {
                    "type": "boolean"
                }
            },
            "required": [
                "label",
                "revoked"
            ],
            "title": "TokenRevoked",
            "type": "object"
        }))
}

pub fn view_delete<C>() -> acid_cat_core::Capability<C, ViewDeleteInput, SavedViews, acid_cat_core::NoFailure, ViewDeleteInput> {
    acid_cat_core::Capability::new("view.delete", "Delete a saved view. A view that no longer exists is no failure. Answers every saved view. One database commit by the caller when something changed.")
        .audience(["web"])
        .input_schema::<ViewDeleteInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "view": {
                    "$ref": "#/$defs/SavedViewId"
                }
            },
            "required": [
                "view"
            ],
            "title": "ViewDeleteInput",
            "type": "object"
        }))
        .output_schema::<SavedViews>(serde_json::json!({
            "$ref": "#/$defs/SavedViews"
        }))
}

pub fn view_list<C>() -> acid_cat_core::Capability<C, (), SavedViews, acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("view.list", "List the saved views of the web app, in their order, with the list's revision. Changes nothing.")
        .read_only()
        .audience(["web"])
        .output_schema::<SavedViews>(serde_json::json!({
            "$ref": "#/$defs/SavedViews"
        }))
}

pub fn view_rename<C>() -> acid_cat_core::Capability<C, ViewRenameInput, SavedViews, FailureNameTakenOrNotFound, ViewRenameInput> {
    acid_cat_core::Capability::new("view.rename", "Rename a saved view. `NotFound` when no view has the id, for example after another page deleted it; else `NameTaken` when another view has the name (trimmed, in any case). Answers every saved view. One database commit by the caller when something changed.")
        .audience(["web"])
        .input_schema::<ViewRenameInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "name": {
                    "$ref": "#/$defs/SavedViewName"
                },
                "view": {
                    "$ref": "#/$defs/SavedViewId"
                }
            },
            "required": [
                "view",
                "name"
            ],
            "title": "ViewRenameInput",
            "type": "object"
        }))
        .output_schema::<SavedViews>(serde_json::json!({
            "$ref": "#/$defs/SavedViews"
        }))
        .failure_schemas::<FailureNameTakenOrNotFound, &str>([
            ("NameTaken", serde_json::json!({
                "$ref": "#/$defs/NameTaken"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
        ])
}

pub fn view_save<C>() -> acid_cat_core::Capability<C, ViewSaveInput, SavedViews, FailureNameTakenOrNotFoundOrRenamedOrTooManyViews, ViewSaveInput> {
    acid_cat_core::Capability::new("view.save", "Save the filters of a page of the web app under a name. Without `replace`, a new view comes last: `NameTaken` when a view has the name (trimmed, in any case), `TooManyViews` when 100 views exist. With `replace`, that view takes the project and filters and keeps its id, name and place: `NotFound` when no view has the id, `Renamed` when its name is no longer `name` (another page renamed it). Both checks are made in the write's transaction, so a page that saw an older list never changes a view it did not mean. Answers every saved view. One database commit by the caller when something changed, and no change to any issue or project.")
        .audience(["web"])
        .input_schema::<ViewSaveInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "filter": {
                    "$ref": "#/$defs/SavedViewFilter"
                },
                "name": {
                    "$ref": "#/$defs/SavedViewName"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "replace": {
                    "$ref": "#/$defs/SavedViewId",
                    "description": "The view whose filters the page replaces: the view it showed under `name`."
                }
            },
            "required": [
                "name",
                "filter"
            ],
            "title": "ViewSaveInput",
            "type": "object"
        }))
        .output_schema::<SavedViews>(serde_json::json!({
            "$ref": "#/$defs/SavedViews"
        }))
        .failure_schemas::<FailureNameTakenOrNotFoundOrRenamedOrTooManyViews, &str>([
            ("NameTaken", serde_json::json!({
                "$ref": "#/$defs/NameTaken"
            })),
            ("NotFound", serde_json::json!({
                "$ref": "#/$defs/NotFound"
            })),
            ("Renamed", serde_json::json!({
                "properties": {
                    "name": {
                        "$ref": "#/$defs/SavedViewName"
                    },
                    "view": {
                        "$ref": "#/$defs/SavedViewId"
                    }
                },
                "required": [
                    "view",
                    "name"
                ],
                "type": "object"
            })),
            ("TooManyViews", serde_json::json!({
                "$ref": "#/$defs/TooManyViews"
            })),
        ])
}

pub fn workspace_export<C>() -> acid_cat_core::Capability<C, WorkspaceExportInput, (), acid_cat_core::NoFailure, WorkspaceExportInput> {
    acid_cat_core::Capability::new("workspace.export", "Export the store at the active Quadratique home to a portable JSONL bundle (current state plus full event history). Writes to `output`, or standard output when omitted or `--output -`. Safe to run with or without a running server.")
        .read_only()
        .audience(["cli"])
        .input_schema::<WorkspaceExportInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "output": {
                    "description": "Destination file path, or `-` with `--output -` (omitted writes to standard output).",
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "title": "WorkspaceExportInput",
            "type": "object"
        }))
}

pub fn workspace_import<C>() -> acid_cat_core::Capability<C, WorkspaceImportInput, WorkspaceImportOutput, acid_cat_core::NoFailure, WorkspaceImportInput> {
    acid_cat_core::Capability::new("workspace.import", "Import a portable JSONL bundle (from `store export` or `quadratique-migrate-doltlite`) into this home's SQLite store. Refuses while a server of this home runs, and refuses an existing SQLite store unless `force` is passed. Reads from `input`, or standard input when omitted or `--input -`.")
        .audience(["cli"])
        .input_schema::<WorkspaceImportInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "force": {
                    "description": "Replace an existing SQLite store atomically.",
                    "type": "boolean"
                },
                "input": {
                    "description": "Source JSONL bundle path, or `-` with `--input -` (omitted reads from standard input).",
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "title": "WorkspaceImportInput",
            "type": "object"
        }))
        .output_schema::<WorkspaceImportOutput>(serde_json::json!({
            "title": "StoreImport",
            "type": "object"
        }))
}

pub fn workspace_init<C>() -> acid_cat_core::Capability<C, WorkspaceInitInput, WorkspaceInitOutput, FailureClaimsHeldOrHumanOnlyOrKeyReserved, WorkspaceInitInput> {
    acid_cat_core::Capability::new("workspace.init", "Set up Quadratique in this git repository, or bring its setup to this build's text after an upgrade. Writes the skill to .agents/skills/quadratique/SKILL.md, adds the Quadratique line to AGENTS.md, and creates the project bound to the repository (key from `key`, else from the folder's name; default branch from `default-branch`, else the remote's HEAD, else the branch checked out in the main worktree, else main; a project that has the repository already is left alone). For a hosted workspace, set `QUADRATIQUE_WORKSPACE=<url>` on first setup after `quadratique login`: init creates the project remotely and caches its canonical remotes in `workspaces.json` so later commands auto-route without `QUADRATIQUE_WORKSPACE`; otherwise init talks to the local server (`server.start`, except with `dry-run`). Never run `server.start` for a hosted workspace. A skill file that holds the text of an earlier build is replaced with this build's; a skill file that holds any other text, which a person wrote, is left as it is. The answer says per file what was done, and its warnings name each kept file with the command that prints this build's text of it (`workspace.init-text`). Its files stay inside the repository; writes no agent configuration and makes no commit: when it wrote a setup file, or one of its own is not committed yet, it gives the commit to run.")
        .audience(["cli"])
        .input_schema::<WorkspaceInitInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "dangerously-take-key": {
                    "default": false,
                    "description": "Human only. Take the key from a project that currently holds or reserves it.",
                    "type": "boolean"
                },
                "default-branch": {
                    "description": "The branch whose commits are merged work.",
                    "maxLength": 255,
                    "minLength": 1,
                    "type": "string"
                },
                "dry-run": {
                    "description": "Write nothing, and answer what init would do.",
                    "type": "boolean"
                },
                "key": {
                    "description": "The project's key. Default: from the folder's name. init checks it as `project.create` does, before it changes anything.",
                    "maxLength": 100,
                    "minLength": 1,
                    "type": "string"
                },
                "name": {
                    "description": "The project's name. Default: its key.",
                    "maxLength": 100,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "title": "WorkspaceInitInput",
            "type": "object"
        }))
        .output_schema::<WorkspaceInitOutput>(serde_json::json!({
            "title": "WorkspaceInit",
            "type": "object"
        }))
        .failure_schemas::<FailureClaimsHeldOrHumanOnlyOrKeyReserved, &str>([
            ("ClaimsHeld", serde_json::json!({
                "$ref": "#/$defs/ClaimsHeld"
            })),
            ("HumanOnly", serde_json::json!({
                "$ref": "#/$defs/HumanOnly"
            })),
            ("KeyReserved", serde_json::json!({
                "$ref": "#/$defs/KeyReserved"
            })),
        ])
}

pub fn workspace_init_text<C>() -> acid_cat_core::Capability<C, WorkspaceInitTextInput, WorkspaceInitTextOutput, acid_cat_core::NoFailure, WorkspaceInitTextInput> {
    acid_cat_core::Capability::new("workspace.init-text", "Write this build's text of one setup file to standard output as it is (for AGENTS.md: its Quadratique line), to merge into a file that init kept. Needs no repository and no server, and writes nothing.")
        .read_only()
        .audience(["cli"])
        .input_schema::<WorkspaceInitTextInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "file": {
                    "description": "The setup file.",
                    "enum": [
                        "SKILL.md",
                        "AGENTS.md"
                    ]
                }
            },
            "required": [
                "file"
            ],
            "title": "WorkspaceInitTextInput",
            "type": "object"
        }))
        .output_schema::<WorkspaceInitTextOutput>(serde_json::json!({
            "contentMediaType": "text/markdown",
            "type": "string"
        }))
}

pub fn workspace_instructions<C>() -> acid_cat_core::Capability<C, (), WorkspaceInstructionsOutput, acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("workspace.instructions", "Give the command reference for agents, and who and where the caller is: its actor, project, branch and worktree. Changes nothing.")
        .read_only()
        .audience(["cli", "mcp", "socket"])
        .output_schema::<WorkspaceInstructionsOutput>(serde_json::json!({
            "properties": {
                "actor": {
                    "$ref": "#/$defs/Actor"
                },
                "branch": {
                    "type": "string"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "text": {
                    "maxLength": 4000,
                    "minLength": 1,
                    "type": "string"
                },
                "worktree": {
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "text",
                "actor"
            ],
            "title": "Instructions",
            "type": "object"
        }))
}

pub fn workspace_verify<C>() -> acid_cat_core::Capability<C, (), WorkspaceVerifyOutput, acid_cat_core::NoFailure, acid_cat_core::NoInput> {
    acid_cat_core::Capability::new("workspace.verify", "Verify the SQLite store at the active Quadratique home (`PRAGMA quick_check(1)`, latest snapshot tail replay, and full event-log replay when event 1 is present). Runs read-only.")
        .read_only()
        .audience(["cli"])
        .output_schema::<WorkspaceVerifyOutput>(serde_json::json!({
            "title": "StoreVerify",
            "type": "object"
        }))
}

pub fn issue_changed<C>() -> acid_cat_core::Event<C, IssueChangedInput, IssueChangedPayload, IssueChangedInput> {
    acid_cat_core::Event::new("issue.changed", "A database commit changed issues or projects. The occurrence gives the commit, its author, the new summary of each issue whose summary changed, at most 500, and the keys of the projects whose own members the commit changed: after one, read `project.list` again. Computed members count: resolving a blocker lists the issues that became ready. With `cut`, the commit changed more: read `project.list` again, and the issues with `issue.list` or the changes with `history.query` from `commit`. After an occurrence with `truncated`, occurrences were skipped: read `project.list` again, and the board with `issue.list` or the changes since the last commit seen with `history.query`. A subscription with `issue` gets only the commits that change that issue, with that issue alone in `issues` and `projects` empty; one with `project`, or with no filter, also gets the commits that change only a project. The cursor is the commit: a subscription that resumes with it gets every later commit.")
        .audience(["cli", "socket", "web"])
        .input_schema::<IssueChangedInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "issue": {
                    "$ref": "#/$defs/IssueId",
                    "description": "Only changes to this issue. A commit that changes only a project is not sent."
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey",
                    "description": "Only changes to this project: its issues, and its own members. Default: every project."
                }
            },
            "title": "IssueChangedInput",
            "type": "object"
        }))
        .payload_schema::<IssueChangedPayload>(serde_json::json!({
            "properties": {
                "at": {
                    "format": "date-time",
                    "type": "string"
                },
                "author": {
                    "$ref": "#/$defs/Actor"
                },
                "commit": {
                    "$ref": "#/$defs/CommitHash"
                },
                "cut": {
                    "const": true,
                    "description": "Present when the commit changed more issues than `issues` lists.",
                    "type": "boolean"
                },
                "issues": {
                    "items": {
                        "$ref": "#/$defs/ChangedIssue"
                    },
                    "maxItems": 500,
                    "type": "array"
                },
                "operation": {
                    "maxLength": 128,
                    "minLength": 1,
                    "type": "string"
                },
                "projects": {
                    "description": "The projects whose name, default branch, repository, workflow or extra fields the commit changed, or that it created.",
                    "items": {
                        "$ref": "#/$defs/ProjectKey"
                    },
                    "type": "array"
                },
                "reason": {
                    "maxLength": 500,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "commit",
                "at",
                "author",
                "operation",
                "issues",
                "projects"
            ],
            "title": "IssueChangedPayload",
            "type": "object"
        }))
}

pub fn view_changed<C>() -> acid_cat_core::Event<C, ViewChangedInput, ViewChangedPayload, ViewChangedInput> {
    acid_cat_core::Event::new("view.changed", "A database commit changed the saved views: the occurrence gives the commit, its author and operation, and every saved view after it with the list's revision. A page that subscribes, or subscribes again after the stream ended, reads `view.list` once it is open, and keeps of the lists it gets the one with the highest revision: this event replays nothing.")
        .audience(["web"])
        .input_schema::<ViewChangedInput>(serde_json::json!({
            "additionalProperties": false,
            "properties": {},
            "title": "ViewChangedInput",
            "type": "object"
        }))
        .payload_schema::<ViewChangedPayload>(serde_json::json!({
            "properties": {
                "at": {
                    "format": "date-time",
                    "type": "string"
                },
                "author": {
                    "$ref": "#/$defs/Actor"
                },
                "commit": {
                    "$ref": "#/$defs/CommitHash"
                },
                "items": {
                    "items": {
                        "$ref": "#/$defs/SavedView"
                    },
                    "maxItems": 100,
                    "type": "array"
                },
                "operation": {
                    "maxLength": 128,
                    "minLength": 1,
                    "type": "string"
                },
                "revision": {
                    "$ref": "#/$defs/SavedViewRevision"
                }
            },
            "required": [
                "commit",
                "at",
                "author",
                "operation",
                "revision",
                "items"
            ],
            "title": "ViewChangedPayload",
            "type": "object"
        }))
}

pub fn declarations<C>() -> acid_cat_core::Declarations<C> {
    acid_cat_core::Declarations::new()
        .capability(auth_login())
        .capability(history_query())
        .capability(issue_advance())
        .capability(issue_claim())
        .capability(issue_create())
        .capability(issue_finish())
        .capability(issue_get())
        .capability(issue_import())
        .capability(issue_link())
        .capability(issue_list())
        .capability(issue_ready())
        .capability(issue_release())
        .capability(issue_update())
        .capability(issues_finish())
        .capability(mcp_serve())
        .capability(notification_create())
        .capability(notification_delete())
        .capability(notification_list())
        .capability(notification_test())
        .capability(notification_update())
        .capability(program_upgrade())
        .capability(project_create())
        .capability(project_list())
        .capability(project_rebind())
        .capability(project_rename())
        .capability(project_update())
        .capability(server_pair())
        .capability(server_sign_out())
        .capability(server_start())
        .capability(server_status())
        .capability(server_stop())
        .capability(session_list())
        .capability(session_revoke())
        .capability(token_create())
        .capability(token_list())
        .capability(token_revoke())
        .capability(view_delete())
        .capability(view_list())
        .capability(view_rename())
        .capability(view_save())
        .capability(workspace_export())
        .capability(workspace_import())
        .capability(workspace_init())
        .capability(workspace_init_text())
        .capability(workspace_instructions())
        .capability(workspace_verify())
        .event(issue_changed())
        .event(view_changed())
}

pub fn application<C: Send + Sync + 'static>() -> acid_cat_core::App<C> {
    acid_cat_core::App::new()
        .title("Quadratique")
        .description("An issue tracker for one human and many AI agents (local server or shared hosted workspace): ready work, atomic claims, full history, and the statuses of the work after the merge.")
        .target_with(
            "cli",
            acid_cat_core::Target {
                surfaces: vec!["cli".into()],
                description: Some("The `quadratique` command line, for the human and for agents in their worktrees. It runs its own commands (`server.*`, `workspace.*`, `auth.login`, `program.upgrade`, `mcp.serve`) in its process, and calls the local server socket or a configured hosted workspace for each other capability and event. It never starts a server: `server.start` does.".into()),
                options: Some(serde_json::json!({
                    "cli": {
                        "aliases": {
                            "claim": {
                                "capability": "issue.claim"
                            },
                            "close": {
                                "capability": "issues.finish"
                            },
                            "create": {
                                "capability": "issue.create"
                            },
                            "finish": {
                                "capability": "issues.finish"
                            },
                            "init": {
                                "capability": "workspace.init"
                            },
                            "init print": {
                                "arguments": [
                                    "file"
                                ],
                                "capability": "workspace.init-text"
                            },
                            "instructions": {
                                "capability": "workspace.instructions"
                            },
                            "issue close": {
                                "capability": "issue.finish"
                            },
                            "issues close": {
                                "capability": "issues.finish"
                            },
                            "login": {
                                "capability": "auth.login"
                            },
                            "mcp": {
                                "capability": "mcp.serve"
                            },
                            "ready": {
                                "capability": "issue.ready"
                            },
                            "release": {
                                "capability": "issue.release"
                            },
                            "show": {
                                "capability": "issue.get"
                            },
                            "store export": {
                                "arguments": [
                                    "output"
                                ],
                                "capability": "workspace.export"
                            },
                            "store import": {
                                "arguments": [
                                    "input"
                                ],
                                "capability": "workspace.import"
                            },
                            "store verify": {
                                "capability": "workspace.verify"
                            },
                            "upgrade": {
                                "capability": "program.upgrade"
                            }
                        },
                        "default": "ready"
                    }
                })),
            },
        )
        .target_with(
            "mcp",
            acid_cat_core::Target {
                surfaces: vec!["mcp".into()],
                description: Some("Coding agents, through the MCP server that `quadratique mcp` starts: the agent interface, to find work, claim it, record it, finish it with evidence, and read the history. The MCP server runs `server.start` itself, and calls the server for each other tool.".into()),
                options: None,
            },
        )
        .target_with(
            "socket",
            acid_cat_core::Target {
                surfaces: vec!["http".into()],
                description: Some("The server's routes on its Unix socket, for the `quadratique` command line and the MCP server of `quadratique mcp`: each capability and event that the server runs for them.".into()),
                options: None,
            },
        )
        .target_with(
            "web",
            acid_cat_core::Target {
                surfaces: vec!["typescript".into(), "http".into()],
                description: Some("The web app of the human, through its TypeScript core.".into()),
                options: None,
            },
        )
        .target_with(
            "webmcp",
            acid_cat_core::Target {
                surfaces: vec!["webmcp".into(), "http".into()],
                description: Some("Agents in the browser, through WebMCP tools of the web app. They act for the human, as the agent `browser`.".into()),
                options: None,
            },
        )
        .r#type("Actor", serde_json::json!({
            "description": "Who made a change: verified `principal` stamped by the server when authenticated, plus self-declared kind and agent metadata.",
            "properties": {
                "harness": {
                    "description": "The coding agent, such as `claude-code` or `codex`.",
                    "maxLength": 64,
                    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                    "type": "string"
                },
                "host": {
                    "description": "What runs the harness, such as `t3`.",
                    "maxLength": 64,
                    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                    "type": "string"
                },
                "hostThread": {
                    "description": "The id of the host's thread or session that runs the agent.",
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                },
                "kind": {
                    "enum": [
                        "human",
                        "agent"
                    ],
                    "type": "string"
                },
                "model": {
                    "description": "The model of the agent.",
                    "maxLength": 128,
                    "minLength": 1,
                    "type": "string"
                },
                "name": {
                    "$ref": "#/$defs/ActorName"
                },
                "parent": {
                    "$ref": "#/$defs/ActorName",
                    "description": "The actor that started this one: the agent whose subagent this is, or that delegated the work."
                },
                "principal": {
                    "$ref": "#/$defs/Principal"
                },
                "role": {
                    "$ref": "#/$defs/Role"
                },
                "session": {
                    "description": "The id of the harness's own session.",
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "kind",
                "name"
            ],
            "type": "object"
        }))
        .r#type("ActorName", serde_json::json!({
            "description": "The name of an actor. An agent's is built from its members, `[<role>]<harness>(<host>)@<worktree directory name>`, each part absent when its member is and `agent` for an absent harness: `[security]claude-code(t3)@fix-login`, `claude-code@fix-login`; through `webmcp`, harness `browser` and no worktree: `browser`. The human's is the login name. The server's own changes are by the agent `quadratique`; a call with no actor is by the agent `agent`.",
            "maxLength": 420,
            "minLength": 1,
            "type": "string"
        }))
        .r#type("AdminOnly", serde_json::json!({
            "type": "object"
        }))
        .r#type("AsOf", serde_json::json!({
            "anyOf": [
                {
                    "$ref": "#/$defs/Time"
                },
                {
                    "$ref": "#/$defs/CommitHash"
                }
            ],
            "description": "Read the state as of a moment: a `Time` (the last database commit at or before it; before the first, an empty board), or a `CommitHash` (`UnknownCommit` when no single commit has it). Default: now.",
            "type": "string"
        }))
        .r#type("Assignee", serde_json::json!({
            "description": "Who must act on the issue: any human, a specific teammate (`user`), or any agent with one role. An issue assigned to someone is ready only for them; one assigned to nobody is ready for everyone. On an issue assigned to a human, an agent cannot claim it or change its status or its assignee.",
            "oneOf": [
                {
                    "additionalProperties": false,
                    "properties": {
                        "kind": {
                            "const": "human",
                            "type": "string"
                        },
                        "user": {
                            "description": "Optional teammate user id; absent means any human.",
                            "maxLength": 128,
                            "minLength": 1,
                            "type": "string"
                        }
                    },
                    "required": [
                        "kind"
                    ],
                    "type": "object"
                },
                {
                    "additionalProperties": false,
                    "properties": {
                        "kind": {
                            "const": "agent",
                            "type": "string"
                        },
                        "role": {
                            "$ref": "#/$defs/Role"
                        }
                    },
                    "required": [
                        "kind",
                        "role"
                    ],
                    "type": "object"
                }
            ]
        }))
        .r#type("AuthSession", serde_json::json!({
            "description": "An active hosted browser session belonging to the authenticated caller.",
            "properties": {
                "createdAt": {
                    "$ref": "#/$defs/Time"
                },
                "current": {
                    "description": "True when this session is the caller's current browser session.",
                    "type": "boolean"
                },
                "expiresAt": {
                    "$ref": "#/$defs/Time"
                },
                "id": {
                    "$ref": "#/$defs/SessionId"
                },
                "lastSeenAt": {
                    "$ref": "#/$defs/Time"
                },
                "userAgent": {
                    "description": "User-Agent recorded when the session was created.",
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "id",
                "createdAt",
                "expiresAt",
                "lastSeenAt",
                "current"
            ],
            "type": "object"
        }))
        .r#type("BadCursor", serde_json::json!({
            "type": "object"
        }))
        .r#type("BaseNotMerged", serde_json::json!({
            "properties": {
                "bases": {
                    "description": "The issues it is stacked on that are not merged: not in the workflow's `merge` status or a later status, or in a status of the canceled category. A move into a canceled status is never refused.",
                    "items": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "type": "array"
                },
                "issue": {
                    "$ref": "#/$defs/IssueId"
                }
            },
            "required": [
                "issue",
                "bases"
            ],
            "type": "object"
        }))
        .r#type("Category", serde_json::json!({
            "description": "The kind of a status. An issue is resolved when its category is completed or canceled.",
            "enum": [
                "backlog",
                "unstarted",
                "started",
                "completed",
                "canceled"
            ],
            "type": "string"
        }))
        .r#type("Change", serde_json::json!({
            "description": "One change to one issue, or to one project, in one database commit. A commit that changes several issues gives one change for each, with the same `commit`.",
            "properties": {
                "at": {
                    "format": "date-time",
                    "type": "string"
                },
                "author": {
                    "$ref": "#/$defs/Actor"
                },
                "branch": {
                    "description": "The git branch of the author's working directory.",
                    "type": "string"
                },
                "commit": {
                    "$ref": "#/$defs/CommitHash"
                },
                "fields": {
                    "items": {
                        "$ref": "#/$defs/FieldChange"
                    },
                    "maxItems": 50,
                    "type": "array"
                },
                "issue": {
                    "$ref": "#/$defs/IssueId",
                    "description": "The issue changed. Absent for a change to the project itself."
                },
                "operation": {
                    "description": "Why the change was made: the capability, such as `issue.claim`, or the server's own work: `git.merged` when the ref watcher sees a merge.",
                    "maxLength": 128,
                    "type": "string"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "reason": {
                    "description": "The free text of the input's `reason`, or the human's words that an agent gave (`humanWords`).",
                    "maxLength": 500,
                    "minLength": 1,
                    "type": "string"
                },
                "worktree": {
                    "description": "The author's worktree.",
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "commit",
                "at",
                "author",
                "operation",
                "project",
                "fields"
            ],
            "type": "object"
        }))
        .r#type("ChangedIssue", serde_json::json!({
            "properties": {
                "fields": {
                    "description": "The names of the fields that changed.",
                    "items": {
                        "maxLength": 64,
                        "minLength": 1,
                        "type": "string"
                    },
                    "maxItems": 50,
                    "type": "array"
                },
                "issue": {
                    "$ref": "#/$defs/IssueSummary"
                }
            },
            "required": [
                "issue",
                "fields"
            ],
            "type": "object"
        }))
        .r#type("Claim", serde_json::json!({
            "description": "Who holds the issue, and where the work happens. Ownership matches `(principal, actor.kind, harness, session)` for sessioned agents, or `(principal, actor.kind, actor.name, machine, worktree)` as fallback. One holder per claim; acting from another worktree changes neither `branch`, `machine` nor `worktree`.",
            "properties": {
                "branch": {
                    "description": "The git branch of the holder.",
                    "type": "string"
                },
                "holder": {
                    "$ref": "#/$defs/Actor"
                },
                "machine": {
                    "description": "Stable id of the client machine that started the claim.",
                    "maxLength": 128,
                    "minLength": 1,
                    "type": "string"
                },
                "since": {
                    "format": "date-time",
                    "type": "string"
                },
                "worktree": {
                    "description": "The absolute path of the holder's worktree.",
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "holder",
                "branch",
                "worktree",
                "since"
            ],
            "type": "object"
        }))
        .r#type("ClaimsHeld", serde_json::json!({
            "properties": {
                "issues": {
                    "description": "The issues of the project that hold a claim.",
                    "items": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "type": "array"
                }
            },
            "required": [
                "issues"
            ],
            "type": "object"
        }))
        .r#type("CommitHash", serde_json::json!({
            "description": "A database commit, by its hash: whole, or its first 7 or more hex digits.",
            "pattern": "^[0-9a-f]{7,64}$",
            "type": "string"
        }))
        .r#type("Cycle", serde_json::json!({
            "properties": {
                "path": {
                    "items": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "type": "array"
                }
            },
            "required": [
                "path"
            ],
            "type": "object"
        }))
        .r#type("Date", serde_json::json!({
            "description": "A day, such as `2030-01-15`.",
            "pattern": "^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)$",
            "type": "string"
        }))
        .r#type("Extra", serde_json::json!({
            "additionalProperties": {
                "maxLength": 300,
                "minLength": 1,
                "type": "string"
            },
            "description": "Free fields, string to string.",
            "maxProperties": 16,
            "propertyNames": {
                "maxLength": 64,
                "pattern": "^[a-z][a-z0-9]*([._-][a-z0-9]+)*$"
            },
            "type": "object"
        }))
        .r#type("FieldChange", serde_json::json!({
            "description": "One field, before and after, each as JSON text; absent: no value. `field` is a member of the issue or of the project, such as `status` or `workflow`. An added note is `notes` with its text in `after` and no `before`.",
            "properties": {
                "after": {
                    "type": "string"
                },
                "before": {
                    "type": "string"
                },
                "field": {
                    "maxLength": 64,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "field"
            ],
            "type": "object"
        }))
        .r#type("GitCommit", serde_json::json!({
            "description": "A git commit, by its whole hash: 40 lowercase hexadecimal digits, or 64 in a SHA-256 repository.",
            "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$",
            "type": "string"
        }))
        .r#type("Held", serde_json::json!({
            "properties": {
                "claim": {
                    "$ref": "#/$defs/Claim"
                },
                "issue": {
                    "$ref": "#/$defs/IssueId"
                }
            },
            "required": [
                "issue",
                "claim"
            ],
            "type": "object"
        }))
        .r#type("HumanOnly", serde_json::json!({
            "type": "object"
        }))
        .r#type("ImportedIssue", serde_json::json!({
            "additionalProperties": false,
            "description": "One issue of an import. A member that it leaves out leaves that member of the issue as it is.",
            "properties": {
                "assignee": {
                    "$ref": "#/$defs/Assignee"
                },
                "description": {
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "key": {
                    "$ref": "#/$defs/SourceKey"
                },
                "labels": {
                    "description": "Replaces every label of the issue.",
                    "items": {
                        "$ref": "#/$defs/Label"
                    },
                    "maxItems": 20,
                    "type": "array"
                },
                "links": {
                    "description": "Replaces every link of the issue.",
                    "items": {
                        "$ref": "#/$defs/Link"
                    },
                    "maxItems": 50,
                    "type": "array"
                },
                "priority": {
                    "$ref": "#/$defs/Priority"
                },
                "relations": {
                    "description": "Replaces every relation from this issue that an import made; a relation made by hand stays.",
                    "items": {
                        "$ref": "#/$defs/ImportedRelation"
                    },
                    "maxItems": 50,
                    "type": "array"
                },
                "title": {
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "key",
                "title"
            ],
            "type": "object"
        }))
        .r#type("ImportedRelation", serde_json::json!({
            "additionalProperties": false,
            "description": "`issue <kind> key`: a relation from the imported issue to the issue of another key of the same source, as `issue.link` makes it.",
            "properties": {
                "key": {
                    "$ref": "#/$defs/SourceKey"
                },
                "kind": {
                    "enum": [
                        "blocks",
                        "related",
                        "duplicate"
                    ],
                    "type": "string"
                }
            },
            "required": [
                "kind",
                "key"
            ],
            "type": "object"
        }))
        .r#type("InvalidRemote", serde_json::json!({
            "properties": {
                "remote": {
                    "maxLength": 512,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "remote"
            ],
            "type": "object"
        }))
        .r#type("Issue", serde_json::json!({
            "properties": {
                "acceptance": {
                    "description": "The acceptance criteria.",
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "assignee": {
                    "$ref": "#/$defs/Assignee"
                },
                "blockedBy": {
                    "description": "The unresolved issues that keep this one from being ready: its blockers, its unresolved children, the blockers of its ancestors, and the issues it is stacked on that give it the reason `stacked`.",
                    "items": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "type": "array"
                },
                "category": {
                    "$ref": "#/$defs/Category"
                },
                "children": {
                    "items": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "type": "array"
                },
                "claim": {
                    "$ref": "#/$defs/Claim"
                },
                "createdAt": {
                    "format": "date-time",
                    "type": "string"
                },
                "createdBy": {
                    "$ref": "#/$defs/Actor"
                },
                "description": {
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "due": {
                    "$ref": "#/$defs/Date"
                },
                "evidence": {
                    "description": "What was checked, from `issue.finish`.",
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                },
                "id": {
                    "$ref": "#/$defs/IssueId"
                },
                "labels": {
                    "items": {
                        "$ref": "#/$defs/Label"
                    },
                    "maxItems": 20,
                    "type": "array"
                },
                "links": {
                    "description": "What the imported issue is about. Empty for an issue made by hand.",
                    "items": {
                        "$ref": "#/$defs/Link"
                    },
                    "maxItems": 50,
                    "type": "array"
                },
                "milestone": {
                    "maxLength": 64,
                    "minLength": 1,
                    "type": "string"
                },
                "notReady": {
                    "description": "Why the issue is not ready; absent when it is.",
                    "items": {
                        "$ref": "#/$defs/NotReadyReason"
                    },
                    "maxItems": 7,
                    "type": "array"
                },
                "notes": {
                    "description": "The last 50 notes, oldest first. A note is never changed or removed; `history.query` with `issue` gives every note.",
                    "items": {
                        "$ref": "#/$defs/Note"
                    },
                    "maxItems": 50,
                    "type": "array"
                },
                "order": {
                    "description": "The position of the issue in lists and boards. Lower comes first.",
                    "type": "number"
                },
                "parent": {
                    "$ref": "#/$defs/IssueId"
                },
                "priority": {
                    "$ref": "#/$defs/Priority"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "ready": {
                    "description": "Computed, never stored. True when the category is unstarted, nobody holds a claim, every blocker and every child is resolved, no ancestor has an unresolved blocker, every issue it is stacked on is in review and the caller works from its branch, or is merged, and the issue is assigned to nobody or to the caller: the human, or the caller's role. A blocker that cannot be read counts as unresolved.",
                    "type": "boolean"
                },
                "relations": {
                    "items": {
                        "$ref": "#/$defs/Relation"
                    },
                    "type": "array"
                },
                "revision": {
                    "description": "Grows by one with each change to the issue's own fields, claims and status moves included; relations leave it. `issue.update` takes it.",
                    "minimum": 1,
                    "type": "integer"
                },
                "source": {
                    "$ref": "#/$defs/Source"
                },
                "status": {
                    "$ref": "#/$defs/Status"
                },
                "title": {
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                },
                "updatedAt": {
                    "format": "date-time",
                    "type": "string"
                },
                "work": {
                    "$ref": "#/$defs/Work"
                }
            },
            "required": [
                "id",
                "project",
                "title",
                "status",
                "category",
                "priority",
                "labels",
                "ready",
                "blockedBy",
                "order",
                "revision",
                "updatedAt",
                "notes",
                "relations",
                "children",
                "createdAt",
                "createdBy",
                "links"
            ],
            "type": "object"
        }))
        .r#type("IssueAnswer", serde_json::json!({
            "description": "The answer about one issue: the issue, with its body, relations and children, under `issue`.",
            "properties": {
                "issue": {
                    "$ref": "#/$defs/Issue"
                },
                "leftForHuman": {
                    "const": true,
                    "description": "The human's words came with `confidence` below `high`: the call applied none of its fields, its `notes` included; only a note of the words was added.",
                    "type": "boolean"
                }
            },
            "required": [
                "issue"
            ],
            "type": "object"
        }))
        .r#type("IssueId", serde_json::json!({
            "description": "An issue, such as `ABC-12`. Derived from the project's renamable key and a server-assigned number; old keys of the project still resolve to the current issue id.",
            "maxLength": 20,
            "pattern": "^[A-Z][A-Z0-9]{1,9}-[1-9][0-9]{0,8}$",
            "type": "string"
        }))
        .r#type("IssueIds", serde_json::json!({
            "properties": {
                "count": {
                    "minimum": 0,
                    "type": "integer"
                },
                "issues": {
                    "description": "The first 200, by id.",
                    "items": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "maxItems": 200,
                    "type": "array"
                }
            },
            "required": [
                "count",
                "issues"
            ],
            "type": "object"
        }))
        .r#type("IssueSummary", serde_json::json!({
            "properties": {
                "assignee": {
                    "$ref": "#/$defs/Assignee"
                },
                "blockedBy": {
                    "description": "The unresolved issues that keep this one from being ready: its blockers, its unresolved children, the blockers of its ancestors, and the issues it is stacked on that give it the reason `stacked`.",
                    "items": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "type": "array"
                },
                "category": {
                    "$ref": "#/$defs/Category"
                },
                "claim": {
                    "$ref": "#/$defs/Claim"
                },
                "due": {
                    "$ref": "#/$defs/Date"
                },
                "id": {
                    "$ref": "#/$defs/IssueId"
                },
                "labels": {
                    "items": {
                        "$ref": "#/$defs/Label"
                    },
                    "maxItems": 20,
                    "type": "array"
                },
                "milestone": {
                    "maxLength": 64,
                    "minLength": 1,
                    "type": "string"
                },
                "notReady": {
                    "description": "Why the issue is not ready; absent when it is.",
                    "items": {
                        "$ref": "#/$defs/NotReadyReason"
                    },
                    "maxItems": 7,
                    "type": "array"
                },
                "order": {
                    "description": "The position of the issue in lists and boards. Lower comes first.",
                    "type": "number"
                },
                "parent": {
                    "$ref": "#/$defs/IssueId"
                },
                "priority": {
                    "$ref": "#/$defs/Priority"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "ready": {
                    "description": "Computed, never stored. True when the category is unstarted, nobody holds a claim, every blocker and every child is resolved, no ancestor has an unresolved blocker, every issue it is stacked on is in review and the caller works from its branch, or is merged, and the issue is assigned to nobody or to the caller: the human, or the caller's role. A blocker that cannot be read counts as unresolved.",
                    "type": "boolean"
                },
                "revision": {
                    "description": "Grows by one with each change to the issue's own fields, claims and status moves included; relations leave it. `issue.update` takes it.",
                    "minimum": 1,
                    "type": "integer"
                },
                "status": {
                    "$ref": "#/$defs/Status"
                },
                "title": {
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                },
                "updatedAt": {
                    "format": "date-time",
                    "type": "string"
                }
            },
            "required": [
                "id",
                "project",
                "title",
                "status",
                "category",
                "priority",
                "labels",
                "ready",
                "blockedBy",
                "order",
                "revision",
                "updatedAt"
            ],
            "type": "object"
        }))
        .r#type("IssueSummaryAnswer", serde_json::json!({
            "description": "The answer about one issue: its summary, under `issue`.",
            "properties": {
                "issue": {
                    "$ref": "#/$defs/IssueSummary"
                },
                "leftForHuman": {
                    "const": true,
                    "description": "The human's words came with `confidence` below `high`: the call applied none of its fields, its `notes` included; only a note of the words was added.",
                    "type": "boolean"
                }
            },
            "required": [
                "issue"
            ],
            "type": "object"
        }))
        .r#type("KeyReserved", serde_json::json!({
            "properties": {
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                }
            },
            "required": [
                "project"
            ],
            "type": "object"
        }))
        .r#type("Label", serde_json::json!({
            "maxLength": 48,
            "pattern": "^[a-z0-9]+([:._-][a-z0-9]+)*$",
            "type": "string"
        }))
        .r#type("LandedCommit", serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "commit": {
                    "$ref": "#/$defs/GitCommit"
                },
                "url": {
                    "description": "Forge commit URL for `commit`.",
                    "maxLength": 2048,
                    "pattern": "^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[^\\s@#?]+$",
                    "type": "string"
                }
            },
            "required": [
                "commit"
            ],
            "type": "object"
        }))
        .r#type("Link", serde_json::json!({
            "additionalProperties": false,
            "description": "A reference: what the issue is about, such as a file (`file`), in a kind that the source names. It changes nothing else.",
            "properties": {
                "id": {
                    "maxLength": 500,
                    "minLength": 1,
                    "type": "string"
                },
                "kind": {
                    "maxLength": 32,
                    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                    "type": "string"
                }
            },
            "required": [
                "kind",
                "id"
            ],
            "type": "object"
        }))
        .r#type("MergedBeforeBase", serde_json::json!({
            "properties": {
                "issues": {
                    "description": "The issues that would be at the `merge` status or later while an issue they are stacked on is not merged.",
                    "items": {
                        "$ref": "#/$defs/IssueId"
                    },
                    "type": "array"
                }
            },
            "required": [
                "issues"
            ],
            "type": "object"
        }))
        .r#type("Move", serde_json::json!({
            "description": "A member of a workflow's `moves`.",
            "enum": [
                "claim",
                "review",
                "merge",
                "release",
                "checks"
            ],
            "type": "string"
        }))
        .r#type("NameTaken", serde_json::json!({
            "properties": {
                "view": {
                    "$ref": "#/$defs/SavedViewId"
                }
            },
            "required": [
                "view"
            ],
            "type": "object"
        }))
        .r#type("NoProject", serde_json::json!({
            "type": "object"
        }))
        .r#type("NoWorkingCopy", serde_json::json!({
            "type": "object"
        }))
        .r#type("NotClaimed", serde_json::json!({
            "properties": {
                "issue": {
                    "$ref": "#/$defs/IssueId"
                }
            },
            "required": [
                "issue"
            ],
            "type": "object"
        }))
        .r#type("NotFound", serde_json::json!({
            "properties": {
                "id": {
                    "maxLength": 64,
                    "minLength": 1,
                    "type": "string"
                },
                "kind": {
                    "enum": [
                        "issue",
                        "project",
                        "view",
                        "session",
                        "notification"
                    ],
                    "type": "string"
                }
            },
            "required": [
                "kind",
                "id"
            ],
            "type": "object"
        }))
        .r#type("NotReadyReason", serde_json::json!({
            "description": "`category`: the status is not of the unstarted category. `blocked`: a blocker of the issue or of an ancestor is unresolved. `children`: a child is unresolved. `stacked`: the unresolved issue is stacked on an issue that is before the workflow's `review` status or canceled, or, when nobody holds it, on an issue in review whose branch the caller's branch does not contain. `assigned`: the issue is assigned, and not to the caller. `claimed`: someone else holds it. `mine`: the caller holds it, as `Claim` defines the holder.",
            "enum": [
                "category",
                "blocked",
                "children",
                "stacked",
                "assigned",
                "claimed",
                "mine"
            ],
            "type": "string"
        }))
        .r#type("Note", serde_json::json!({
            "description": "One note on an issue, for whoever comes next. Notes only grow: none is changed or removed.",
            "properties": {
                "at": {
                    "format": "date-time",
                    "type": "string"
                },
                "author": {
                    "$ref": "#/$defs/ActorName"
                },
                "text": {
                    "maxLength": 20000,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "text",
                "author",
                "at"
            ],
            "type": "object"
        }))
        .r#type("NotificationEvent", serde_json::json!({
            "description": "High-signal commit event that can trigger an outgoing notification.",
            "enum": [
                "human_assigned",
                "decision_needed",
                "review_requested",
                "checks_failed"
            ],
            "type": "string"
        }))
        .r#type("NotificationFormat", serde_json::json!({
            "description": "Payload format for an outgoing notification sink: canonical JSON (`json`) or Discord embed (`discord`).",
            "enum": [
                "json",
                "discord"
            ],
            "type": "string"
        }))
        .r#type("NotificationSink", serde_json::json!({
            "description": "Redacted summary of a configured outgoing notification sink. Destination path, query, tokens, and signing secrets are write-only and never returned.",
            "properties": {
                "createdAt": {
                    "$ref": "#/$defs/Time"
                },
                "createdBy": {
                    "$ref": "#/$defs/ActorName"
                },
                "enabled": {
                    "description": "False when delivery to this sink is paused.",
                    "type": "boolean"
                },
                "events": {
                    "description": "Events that trigger this sink.",
                    "items": {
                        "$ref": "#/$defs/NotificationEvent"
                    },
                    "maxItems": 4,
                    "type": "array"
                },
                "format": {
                    "$ref": "#/$defs/NotificationFormat"
                },
                "hasSecret": {
                    "description": "True when an HMAC-SHA256 signing secret is configured.",
                    "type": "boolean"
                },
                "id": {
                    "$ref": "#/$defs/NotificationSinkId"
                },
                "name": {
                    "$ref": "#/$defs/NotificationSinkName"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "updatedAt": {
                    "$ref": "#/$defs/Time"
                },
                "updatedBy": {
                    "$ref": "#/$defs/ActorName"
                },
                "urlHost": {
                    "description": "HTTPS host of the configured destination URL (path and query redacted).",
                    "maxLength": 255,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "id",
                "name",
                "format",
                "urlHost",
                "hasSecret",
                "events",
                "enabled",
                "createdAt",
                "updatedAt"
            ],
            "type": "object"
        }))
        .r#type("NotificationSinkId", serde_json::json!({
            "description": "Stable server-assigned id of a notification sink, such as `snk_...`.",
            "maxLength": 64,
            "minLength": 1,
            "type": "string"
        }))
        .r#type("NotificationSinkName", serde_json::json!({
            "description": "Unique lowercase slug name of a notification sink, such as `ops-discord` or `ci-webhook`.",
            "maxLength": 64,
            "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
            "type": "string"
        }))
        .r#type("Principal", serde_json::json!({
            "description": "Verified caller identity stamped by the server from authentication.",
            "properties": {
                "id": {
                    "description": "Authenticated user id or service/workspace token id.",
                    "maxLength": 128,
                    "minLength": 1,
                    "type": "string"
                },
                "kind": {
                    "enum": [
                        "user",
                        "token"
                    ],
                    "type": "string"
                }
            },
            "required": [
                "kind",
                "id"
            ],
            "type": "object"
        }))
        .r#type("Priority", serde_json::json!({
            "description": "0 none, 1 urgent, 2 high, 3 medium, 4 low.",
            "maximum": 4,
            "minimum": 0,
            "type": "integer"
        }))
        .r#type("Project", serde_json::json!({
            "properties": {
                "defaultBranch": {
                    "description": "The branch whose commits are merged work.",
                    "type": "string"
                },
                "extra": {
                    "$ref": "#/$defs/Extra"
                },
                "key": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "name": {
                    "maxLength": 100,
                    "minLength": 1,
                    "type": "string"
                },
                "oldKeys": {
                    "description": "Previous keys of this project that still resolve to it.",
                    "items": {
                        "$ref": "#/$defs/ProjectKey"
                    },
                    "type": "array"
                },
                "remote": {
                    "$ref": "#/$defs/RemoteUrl"
                },
                "repository": {
                    "description": "The absolute git common directory of the bound repository. Every worktree of it belongs to this project.",
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                },
                "workflow": {
                    "$ref": "#/$defs/Workflow"
                }
            },
            "required": [
                "key",
                "name",
                "workflow"
            ],
            "type": "object"
        }))
        .r#type("ProjectKey", serde_json::json!({
            "description": "The key of a project, the prefix of its issue ids, such as `ABC`.",
            "maxLength": 10,
            "pattern": "^[A-Z][A-Z0-9]{1,9}$",
            "type": "string"
        }))
        .r#type("ProjectWriteResult", serde_json::json!({
            "properties": {
                "defaultBranch": {
                    "description": "The branch whose commits are merged work.",
                    "type": "string"
                },
                "extra": {
                    "$ref": "#/$defs/Extra"
                },
                "key": {
                    "$ref": "#/$defs/ProjectKey"
                },
                "name": {
                    "maxLength": 100,
                    "minLength": 1,
                    "type": "string"
                },
                "oldKeys": {
                    "description": "Previous keys of this project that still resolve to it.",
                    "items": {
                        "$ref": "#/$defs/ProjectKey"
                    },
                    "type": "array"
                },
                "remote": {
                    "$ref": "#/$defs/RemoteUrl"
                },
                "repository": {
                    "description": "The absolute git common directory of the bound repository. Every worktree of it belongs to this project.",
                    "maxLength": 4096,
                    "minLength": 1,
                    "type": "string"
                },
                "takenFrom": {
                    "$ref": "#/$defs/ProjectKey",
                    "description": "When `dangerously-take-key` took the key from another project, that project's current key."
                },
                "workflow": {
                    "$ref": "#/$defs/Workflow"
                }
            },
            "required": [
                "key",
                "name",
                "workflow"
            ],
            "type": "object"
        }))
        .r#type("Relation", serde_json::json!({
            "properties": {
                "category": {
                    "$ref": "#/$defs/Category"
                },
                "direction": {
                    "description": "`outgoing`: this issue is A in `A <kind> B`. `incoming`: this issue is B.",
                    "enum": [
                        "outgoing",
                        "incoming"
                    ],
                    "type": "string"
                },
                "issue": {
                    "$ref": "#/$defs/IssueId"
                },
                "kind": {
                    "$ref": "#/$defs/RelationKind"
                },
                "status": {
                    "$ref": "#/$defs/Status"
                },
                "title": {
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "kind",
                "direction",
                "issue",
                "title",
                "status",
                "category"
            ],
            "type": "object"
        }))
        .r#type("RelationKind", serde_json::json!({
            "description": "`A blocks B`: B is not ready while A is unresolved. `A duplicate B`: A tracks the same work as B. `A discovered-from B`: A was found while working on B. `A stacked-on B`: A's branch starts from B's branch; A is ready once B is in review, for a caller whose branch contains B's, or once B is merged, and A moves to the `merge` status only after B. Only `blocks` and `stacked-on` affect readiness.",
            "enum": [
                "blocks",
                "related",
                "duplicate",
                "discovered-from",
                "stacked-on"
            ],
            "type": "string"
        }))
        .r#type("RemoteUrl", serde_json::json!({
            "description": "Canonical HTTPS URL of a hosted Git repository (GitHub, GitLab including subgroups, Forgejo/Gitea, or Bitbucket), with credentials and `.git` stripped.",
            "maxLength": 512,
            "pattern": "^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)+$",
            "type": "string"
        }))
        .r#type("RepositoryBound", serde_json::json!({
            "properties": {
                "project": {
                    "$ref": "#/$defs/ProjectKey"
                }
            },
            "required": [
                "project"
            ],
            "type": "object"
        }))
        .r#type("Resolved", serde_json::json!({
            "properties": {
                "issue": {
                    "$ref": "#/$defs/IssueId"
                },
                "status": {
                    "$ref": "#/$defs/Status",
                    "description": "The status of the canceled category that the issue is in."
                }
            },
            "required": [
                "issue",
                "status"
            ],
            "type": "object"
        }))
        .r#type("Role", serde_json::json!({
            "description": "A kind of work that agents are launched for, such as `security` or `web-design`. Several agents can have one role at once. An invalid `QUADRATIQUE_ROLE` makes the `quadratique` command fail before it calls the server.",
            "maxLength": 32,
            "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
            "type": "string"
        }))
        .r#type("SavedView", serde_json::json!({
            "description": "A named filter of the web app. It belongs to the data folder, and so to the human.",
            "properties": {
                "filter": {
                    "$ref": "#/$defs/SavedViewFilter"
                },
                "id": {
                    "$ref": "#/$defs/SavedViewId"
                },
                "name": {
                    "$ref": "#/$defs/SavedViewName"
                },
                "project": {
                    "$ref": "#/$defs/ProjectKey",
                    "description": "The project whose issues the view shows. Absent: every project."
                }
            },
            "required": [
                "id",
                "name",
                "filter"
            ],
            "type": "object"
        }))
        .r#type("SavedViewFilter", serde_json::json!({
            "description": "The filters of a saved view, as the query of the web app's address that shows them, such as `label=web&ready=true`. Empty for no filter. The server keeps it as it is given. The limit is about twice the longest query the web app's filters can make (4,265 characters: every list at its cap and a search of 200 four-byte characters, percent-encoded).",
            "maxLength": 8192,
            "type": "string"
        }))
        .r#type("SavedViewId", serde_json::json!({
            "description": "A saved view, such as `v3`. The server gives the id; it never changes and no other view of the data folder ever has it.",
            "maxLength": 20,
            "pattern": "^v[1-9][0-9]{0,8}$",
            "type": "string"
        }))
        .r#type("SavedViewName", serde_json::json!({
            "description": "The name of a saved view. The server keeps it without its leading and trailing spaces. Two views never have names that are the same once trimmed and lowercased.",
            "maxLength": 100,
            "minLength": 1,
            "pattern": "\\S",
            "type": "string"
        }))
        .r#type("SavedViewRevision", serde_json::json!({
            "description": "The revision of the list of saved views. It grows with each database commit that changes the list and never goes back: of two lists, the one with the higher revision is newer.",
            "minimum": 0,
            "type": "integer"
        }))
        .r#type("SavedViews", serde_json::json!({
            "description": "Every saved view, in the order the web app shows them, under `items`, at most 100: every write and every `view.changed` carries the whole list, and 100 views of the longest filter stay under 1 MiB.",
            "properties": {
                "items": {
                    "items": {
                        "$ref": "#/$defs/SavedView"
                    },
                    "maxItems": 100,
                    "type": "array"
                },
                "revision": {
                    "$ref": "#/$defs/SavedViewRevision"
                }
            },
            "required": [
                "revision",
                "items"
            ],
            "type": "object"
        }))
        .r#type("SessionId", serde_json::json!({
            "description": "Stable id of a hosted OAuth browser session.",
            "maxLength": 128,
            "minLength": 1,
            "type": "string"
        }))
        .r#type("Source", serde_json::json!({
            "additionalProperties": false,
            "description": "Where an imported issue comes from: its source and its key there; absent for an issue made by hand. The next complete import of the source finishes the issue when its key is gone.",
            "properties": {
                "key": {
                    "maxLength": 200,
                    "minLength": 1,
                    "type": "string"
                },
                "name": {
                    "maxLength": 32,
                    "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
                    "type": "string"
                }
            },
            "required": [
                "name",
                "key"
            ],
            "type": "object"
        }))
        .r#type("SourceKey", serde_json::json!({
            "description": "The issue's key in its source, the same from import to import.",
            "maxLength": 200,
            "minLength": 1,
            "type": "string"
        }))
        .r#type("SourceName", serde_json::json!({
            "description": "The system that imported issues come from, such as `linter`, `scanner` or `errors`.",
            "maxLength": 32,
            "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
            "type": "string"
        }))
        .r#type("Status", serde_json::json!({
            "description": "A status of the project's workflow, by its key, such as `in-review`. Rules read its category, its place in the workflow's `statuses` and the workflow's `moves`, never its key.",
            "maxLength": 32,
            "pattern": "^[a-z][a-z0-9]*(-[a-z0-9]+)*$",
            "type": "string"
        }))
        .r#type("Time", serde_json::json!({
            "description": "A moment in UTC, to the second, such as `2030-01-15T09:30:00Z`.",
            "pattern": "^([0-9]{4}-((0[13578]|1[02])-(0[1-9]|[12][0-9]|3[01])|(0[469]|11)-(0[1-9]|[12][0-9]|30)|02-(0[1-9]|1[0-9]|2[0-8]))|([0-9]{2}(0[48]|[2468][048]|[13579][26])|([02468][048]|[13579][26])00)-02-29)T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]Z$",
            "type": "string"
        }))
        .r#type("TooManyViews", serde_json::json!({
            "properties": {
                "most": {
                    "const": 100,
                    "type": "integer"
                }
            },
            "required": [
                "most"
            ],
            "type": "object"
        }))
        .r#type("UnknownCommit", serde_json::json!({
            "properties": {
                "commit": {
                    "pattern": "^[0-9a-f]{7,64}$",
                    "type": "string"
                }
            },
            "required": [
                "commit"
            ],
            "type": "object"
        }))
        .r#type("UnknownStatus", serde_json::json!({
            "properties": {
                "status": {
                    "$ref": "#/$defs/Status"
                },
                "statuses": {
                    "description": "The statuses of the project's workflow.",
                    "items": {
                        "$ref": "#/$defs/Status"
                    },
                    "maxItems": 20,
                    "type": "array"
                }
            },
            "required": [
                "status",
                "statuses"
            ],
            "type": "object"
        }))
        .r#type("Work", serde_json::json!({
            "additionalProperties": false,
            "description": "Where the issue's work is in git, read from the project's repository or canonical remote: only `issue.get` gives it, and only for an issue with a branch or a landed commit. Links are built from normalized GitHub, GitLab, Forgejo/Gitea, or Bitbucket remotes without contacting the forge.",
            "properties": {
                "branch": {
                    "description": "The branch of the issue's claim, or of its last claim once the claim has ended; else the branch that landed it.",
                    "type": "string"
                },
                "commits": {
                    "description": "The commits on the default branch that landed the issue: a branch's tip, or a commit whose `Refs` trailer names it.",
                    "items": {
                        "$ref": "#/$defs/LandedCommit"
                    },
                    "type": "array"
                },
                "pullRequest": {
                    "description": "Forge pull/merge request URL for `branch`. Absent when the branch is the default branch or no supported remote is bound.",
                    "maxLength": 2048,
                    "pattern": "^https://[a-z0-9-]+(\\.[a-z0-9-]+)+(:[0-9]{1,5})?/[^\\s@#?]+$",
                    "type": "string"
                }
            },
            "required": [
                "commits"
            ],
            "type": "object"
        }))
        .r#type("Workflow", serde_json::json!({
            "additionalProperties": false,
            "default": {
                "moves": {
                    "checks": "done",
                    "claim": "in-progress",
                    "merge": "merged",
                    "release": "todo",
                    "review": "in-review"
                },
                "statuses": [
                    {
                        "category": "backlog",
                        "key": "backlog",
                        "name": "Backlog"
                    },
                    {
                        "category": "unstarted",
                        "key": "todo",
                        "name": "Todo"
                    },
                    {
                        "category": "started",
                        "key": "in-progress",
                        "name": "In progress"
                    },
                    {
                        "category": "started",
                        "key": "in-review",
                        "name": "In review"
                    },
                    {
                        "category": "started",
                        "key": "merged",
                        "name": "Merged"
                    },
                    {
                        "category": "completed",
                        "key": "done",
                        "name": "Done"
                    },
                    {
                        "category": "canceled",
                        "key": "canceled",
                        "name": "Canceled"
                    }
                ]
            },
            "description": "A project's statuses, and the status that each move of the server puts an issue in. Each key is once in `statuses` (`DuplicateStatus` otherwise). Each move names a status of the workflow, of the category it requires, the `merge` status is neither the `claim` nor the `review` status, and the `checks` status comes after the `merge` status, which it needs (`InvalidMove` otherwise). `project.create` gives the default.",
            "properties": {
                "moves": {
                    "additionalProperties": false,
                    "properties": {
                        "checks": {
                            "$ref": "#/$defs/Status",
                            "description": "A status of the category backlog, unstarted, started or completed. Optional. Used by the ref watcher: every check of the commit that landed the issue on the default branch passed; a commit with a `.github/workflows/*.{yml,yaml}` workflow that triggers on `push` (or cannot be parsed) waits for a run of GitHub Actions, and one without such a workflow and without checks passes. A status after the `merge` status, so it needs a `merge` move. Without it, an issue stays in the `merge` status until someone moves it."
                        },
                        "claim": {
                            "$ref": "#/$defs/Status",
                            "description": "A status of the category started. Used by `issue.claim`."
                        },
                        "merge": {
                            "$ref": "#/$defs/Status",
                            "description": "A status of the category started or completed. Optional. Used by `issue.finish` and the ref watcher: the work is in the default branch. Completed when the project has no step after the merge. Leave it out for a project with no git repository: `issue.finish` then moves to the first completed status where it would move to this one, the ref watcher moves nothing, `issue.advance` fails with `NotAfterMerge`, and an issue counts as merged from the first completed status on."
                        },
                        "release": {
                            "$ref": "#/$defs/Status",
                            "description": "A status of the category unstarted. Used by `issue.release`."
                        },
                        "review": {
                            "$ref": "#/$defs/Status",
                            "description": "A status of the category started. Used by `issue.finish`: the work is finished and waits for its merge."
                        }
                    },
                    "required": [
                        "claim",
                        "review",
                        "release"
                    ],
                    "type": "object"
                },
                "statuses": {
                    "description": "In board order, each key once.",
                    "items": {
                        "$ref": "#/$defs/WorkflowStatus"
                    },
                    "maxItems": 20,
                    "minItems": 3,
                    "type": "array"
                }
            },
            "required": [
                "statuses",
                "moves"
            ],
            "type": "object"
        }))
        .r#type("WorkflowStatus", serde_json::json!({
            "additionalProperties": false,
            "properties": {
                "category": {
                    "$ref": "#/$defs/Category"
                },
                "key": {
                    "$ref": "#/$defs/Status"
                },
                "name": {
                    "description": "The name that people read, such as `In review`.",
                    "maxLength": 32,
                    "minLength": 1,
                    "type": "string"
                }
            },
            "required": [
                "key",
                "name",
                "category"
            ],
            "type": "object"
        }))
}
