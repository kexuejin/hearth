//! `hearth-runtime`: Native `tokio` runtime driving `hearth-core`.

pub mod driver;
pub mod mcp;
pub mod memory;
pub mod persistence;
pub mod skill_fs;
pub mod subagent;
pub mod tools;
pub mod workspace;

pub use driver::{CancelToken, HostCallbacks, RuntimeConfig, RuntimeDriver, TurnTelemetry};
pub use mcp::{McpHttpClient, McpStdioClient};
pub use memory::{
    MemoryDeleteTool, MemoryEntry, MemorySaveTool, MemorySearchHit, MemorySearchTool, MemoryStore,
};
pub use persistence::{redact_sensitive_text, JsonlPersistence, SessionIndex, SessionRecord};
pub use skill_fs::{default_skill_roots, scan_skill_roots, ScannedSkill, SkillLock, SkillScanReport};
pub use subagent::{DelegateTaskTool, SubagentOrchestrator, SubagentOutcome, SubagentTask};
pub use tools::{RuntimeTool, ToolExecutionPolicy, ToolRouter};
pub use workspace::{
    compose_system_prompt_with_workspace, load_workspace_instructions, WorkspaceInstructions,
    MAX_WORKSPACE_INSTRUCTIONS_BYTES,
};
