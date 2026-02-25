use super::traits::{Tool, ToolResult};
use crate::config::VibeKanbanConfig;
use crate::security::{policy::ToolOperation, SecurityPolicy};
use async_trait::async_trait;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rmcp::model::CallToolRequestParam;
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::ServiceExt;

pub struct VibeKanbanTool {
    security: Arc<SecurityPolicy>,
    config: VibeKanbanConfig,
}

impl VibeKanbanTool {
    pub fn new(security: Arc<SecurityPolicy>, config: VibeKanbanConfig) -> Self {
        Self { security, config }
    }

    fn validate_config(&self) -> anyhow::Result<()> {
        if !self.config.enabled {
            anyhow::bail!("vibe_kanban tool is disabled (set [vibe_kanban].enabled=true)");
        }

        if self.config.command.trim().is_empty() {
            anyhow::bail!("vibe_kanban.command must not be empty");
        }

        if self.config.timeout_secs == 0 {
            anyhow::bail!("vibe_kanban.timeout_secs must be > 0");
        }

        let command_trimmed = self.config.command.trim();
        if command_trimmed == "cargo" && self.config.cwd.as_deref().is_none_or(str::is_empty) {
            anyhow::bail!(
                "vibe_kanban.command is 'cargo' but vibe_kanban.cwd is not set. Set [vibe_kanban].cwd to your Vibe Kanban repository root (e.g. ../vibe-kanban)."
            );
        }

        Ok(())
    }

    fn expanded_cwd(&self) -> Option<PathBuf> {
        self.config.cwd.as_deref().and_then(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return None;
            }
            let expanded = shellexpand::tilde(trimmed);
            Some(PathBuf::from(expanded.as_ref()))
        })
    }

    fn render_call_tool_result(result: &rmcp::model::CallToolResult) -> String {
        if let Some(value) = result.structured_content.as_ref() {
            return serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
        }

        let mut out = String::new();
        for content in &result.content {
            if let Some(text) = content.as_text() {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(text.text.trim_end());
                continue;
            }

            if let Some(resource) = content.as_resource() {
                let text = match &resource.resource {
                    rmcp::model::ResourceContents::TextResourceContents { text, .. } => {
                        text.as_str()
                    }
                    _ => "",
                };
                if !text.trim().is_empty() {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(text.trim_end());
                }
            }
        }

        out
    }

    async fn call_mcp_tool(
        &self,
        tool_name: &str,
        arguments: Option<serde_json::Value>,
    ) -> anyhow::Result<rmcp::model::CallToolResult> {
        self.validate_config()?;

        let cmd = tokio::process::Command::new(self.config.command.trim()).configure(|cmd| {
            if !self.config.args.is_empty() {
                cmd.args(&self.config.args);
            }

            if let Some(cwd) = self.expanded_cwd() {
                cmd.current_dir(cwd);
            }

            if let Some(url) = self
                .config
                .backend_url
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                cmd.env("VIBE_BACKEND_URL", url);
            }
        });

        let arguments = match arguments {
            Some(value) => Some(
                value
                    .as_object()
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("MCP tool arguments must be a JSON object"))?,
            ),
            None => None,
        };

        let transport = TokioChildProcess::new(cmd)?;
        let service = ().serve(transport).await?;

        let timeout = Duration::from_secs(self.config.timeout_secs.max(1));
        let result = tokio::time::timeout(
            timeout,
            service.call_tool(CallToolRequestParam {
                name: tool_name.to_string().into(),
                arguments,
            }),
        )
        .await
        .map_err(|_| anyhow::anyhow!("MCP tool call timed out after {}s", timeout.as_secs()))??;

        // Best-effort graceful shutdown; if it fails, dropping the service will still kill the child.
        let _ = tokio::time::timeout(Duration::from_secs(3), service.cancel()).await;

        Ok(result)
    }
}

#[async_trait]
impl Tool for VibeKanbanTool {
    fn name(&self) -> &str {
        "vibe_kanban"
    }

    fn description(&self) -> &str {
        "Interact with a Vibe Kanban backend via its MCP task server (stdio). Supports listing projects/tasks and creating/updating tasks and attempts."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "operation": {
                    "type": "string",
                    "description": "Vibe Kanban MCP operation to run",
                    "enum": [
                        "get_context",
                        "list_projects",
                        "list_repos",
                        "list_tasks",
                        "list_task_attempts",
                        "get_task",
                        "create_task",
                        "update_task",
                        "delete_task",
                        "start_task_attempt",
                        "follow_up"
                    ]
                },
                "project_id": { "type": "string", "description": "Project id (UUID) for list_repos/list_tasks/create_task" },
                "task_id": { "type": "string", "description": "Task id (UUID) for get_task/update_task/delete_task/start_task_attempt/list_task_attempts" },
                "title": { "type": "string", "description": "Task title for create_task/update_task" },
                "description": { "type": "string", "description": "Task description for create_task/update_task" },
                "status": { "type": "string", "description": "Task status for list_tasks (filter) or update_task (todo|inprogress|inreview|done|cancelled)" },
                "limit": { "type": "integer", "description": "Max tasks to return for list_tasks (default 50)" },
                "executor": { "type": "string", "description": "Executor for start_task_attempt (CLAUDE_CODE|CODEX|GEMINI|CURSOR_AGENT|OPENCODE)" },
                "variant": { "type": "string", "description": "Optional executor variant for start_task_attempt/follow_up" },
                "repos": {
                    "type": "array",
                    "description": "Repos for start_task_attempt (each requires repo_id + target_branch)",
                    "items": {
                        "type": "object",
                        "properties": {
                            "repo_id": { "type": "string" },
                            "target_branch": { "type": "string" }
                        },
                        "required": ["repo_id", "target_branch"]
                    }
                },
                "attempt_id": { "type": "string", "description": "Attempt id (UUID) for follow_up" },
                "session_id": { "type": "string", "description": "Session id (UUID) for follow_up" },
                "action": { "type": "string", "description": "Follow-up action (send|queue|cancel)" },
                "prompt": { "type": "string", "description": "Follow-up prompt for send/queue" }
            },
            "required": ["operation"]
        })
    }

    async fn execute(&self, args: serde_json::Value) -> anyhow::Result<ToolResult> {
        let operation = args
            .get("operation")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow::anyhow!("Missing 'operation' parameter"))?;

        let operation_name = format!("vibe_kanban.{operation}");
        let op_kind = match operation {
            "get_context" | "list_projects" | "list_repos" | "list_tasks"
            | "list_task_attempts" | "get_task" => ToolOperation::Read,
            "create_task" | "update_task" | "delete_task" | "start_task_attempt" | "follow_up" => {
                ToolOperation::Act
            }
            _ => {
                return Ok(ToolResult {
                    success: false,
                    output: String::new(),
                    error: Some(format!("Unknown operation: {operation}")),
                });
            }
        };

        if let Err(reason) = self
            .security
            .enforce_tool_operation(op_kind, &operation_name)
        {
            return Ok(ToolResult {
                success: false,
                output: String::new(),
                error: Some(reason),
            });
        }

        let (tool_name, tool_args) = match operation {
            "get_context" | "list_projects" => (operation, None),
            "list_repos" => {
                let project_id = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'project_id' parameter"))?;
                (
                    operation,
                    Some(json!({
                        "project_id": project_id,
                    })),
                )
            }
            "list_tasks" => {
                let project_id = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'project_id' parameter"))?;
                let status = args
                    .get("status")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                let limit = args.get("limit").and_then(|v| v.as_i64()).map(|v| {
                    // Server defaults to 50; keep a safe cap on the client side.
                    v.clamp(1, 200)
                });
                (
                    operation,
                    Some(json!({
                        "project_id": project_id,
                        "status": status,
                        "limit": limit,
                    })),
                )
            }
            "list_task_attempts" => {
                let task_id = args
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'task_id' parameter"))?;
                (
                    operation,
                    Some(json!({
                        "task_id": task_id,
                    })),
                )
            }
            "get_task" => {
                let task_id = args
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'task_id' parameter"))?;
                (
                    operation,
                    Some(json!({
                        "task_id": task_id,
                    })),
                )
            }
            "create_task" => {
                let project_id = args
                    .get("project_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'project_id' parameter"))?;
                let title = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'title' parameter"))?;
                let description = args
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                (
                    operation,
                    Some(json!({
                        "project_id": project_id,
                        "title": title,
                        "description": description,
                    })),
                )
            }
            "update_task" => {
                let task_id = args
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'task_id' parameter"))?;
                let title = args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                let description = args
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                let status = args
                    .get("status")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                if title.is_none() && description.is_none() && status.is_none() {
                    return Ok(ToolResult {
                        success: false,
                        output: String::new(),
                        error: Some(
                            "update_task requires at least one of: title, description, status"
                                .into(),
                        ),
                    });
                }
                (
                    operation,
                    Some(json!({
                        "task_id": task_id,
                        "title": title,
                        "description": description,
                        "status": status,
                    })),
                )
            }
            "delete_task" => {
                let task_id = args
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'task_id' parameter"))?;
                (
                    operation,
                    Some(json!({
                        "task_id": task_id,
                    })),
                )
            }
            "start_task_attempt" => {
                let task_id = args
                    .get("task_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'task_id' parameter"))?;
                let executor = args
                    .get("executor")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'executor' parameter"))?;
                let variant = args
                    .get("variant")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                let repos = args.get("repos").cloned().filter(|v| v.is_array());
                let repos = repos.ok_or_else(|| {
                    anyhow::anyhow!("Missing or invalid 'repos' parameter (expected array)")
                })?;

                (
                    operation,
                    Some(json!({
                        "task_id": task_id,
                        "executor": executor,
                        "variant": variant,
                        "repos": repos,
                    })),
                )
            }
            "follow_up" => {
                let action = args
                    .get("action")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| {
                        anyhow::anyhow!("Missing 'action' parameter (send|queue|cancel)")
                    })?;
                let action = action.to_ascii_lowercase();
                if !matches!(action.as_str(), "send" | "queue" | "cancel") {
                    return Ok(ToolResult {
                        success: false,
                        output: String::new(),
                        error: Some(
                            "Invalid action for follow_up (expected: send|queue|cancel)".into(),
                        ),
                    });
                }

                let attempt_id = args
                    .get("attempt_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                let session_id = args
                    .get("session_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                if attempt_id.is_none() && session_id.is_none() {
                    return Ok(ToolResult {
                        success: false,
                        output: String::new(),
                        error: Some("follow_up requires attempt_id or session_id".into()),
                    });
                }

                let prompt = args
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());
                if matches!(action.as_str(), "send" | "queue") && prompt.is_none() {
                    return Ok(ToolResult {
                        success: false,
                        output: String::new(),
                        error: Some("follow_up action send/queue requires prompt".into()),
                    });
                }

                let variant = args
                    .get("variant")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty());

                (
                    operation,
                    Some(json!({
                        "session_id": session_id,
                        "attempt_id": attempt_id,
                        "prompt": prompt,
                        "action": action,
                        "variant": variant,
                    })),
                )
            }
            _ => unreachable!("operation handled above"),
        };

        let result = self.call_mcp_tool(tool_name, tool_args).await?;
        let output = Self::render_call_tool_result(&result);
        let is_error = result.is_error.unwrap_or(false);

        Ok(ToolResult {
            success: !is_error,
            output,
            error: if is_error {
                Some("MCP tool returned error".into())
            } else {
                None
            },
        })
    }
}
