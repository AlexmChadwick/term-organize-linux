// SPDX-License-Identifier: AGPL-3.0-only
//! MCP stdio server. Protocol revision 2025-06-18.

use crate::tools::{self, ToolError};
use rmcp::handler::server::common::FromContextPart;
use rmcp::handler::server::tool::{ToolCallContext, ToolRouter};
use rmcp::model::{
    CallToolResponse, CallToolResult, Implementation, ProtocolVersion, ServerCapabilities,
    ServerConfig,
};
use rmcp::schemars::{self, JsonSchema};
use rmcp::{tool, tool_handler, tool_router, ServerHandler};
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_path_to_error::Segment;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use termorganize_core::email::redact_json_emails;

pub const INSTRUCTIONS: &str = "Unofficial Northeastern course planner. Not affiliated with, endorsed by, or sponsored by Northeastern University or Sandbox. Reads the bundled Fall 2026 and Spring 2027 catalogs only. Can read and update degree plans stored in the local Term Organize user file. Does not use the network, does not log in, and does not return the stored student name or student ID fields.";

const WRITE_TOOLS: &[&str] = &[
    "create_plan",
    "rename_plan",
    "add_course",
    "remove_course",
    "move_course",
    "set_section",
    "set_credits",
    "apply_reorganize",
    "delete_plan",
];

pub struct TermOrganize {
    tool_router: ToolRouter<Self>,
    data_dir: PathBuf,
    read_only: bool,
}

impl TermOrganize {
    pub fn new(data_dir: PathBuf, read_only: bool) -> Self {
        Self {
            tool_router: Self::tool_router(),
            data_dir,
            read_only,
        }
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn tool_definitions(&self) -> Vec<rmcp::model::Tool> {
        self.tool_router
            .list_all()
            .into_iter()
            .filter(|tool| !(self.read_only && WRITE_TOOLS.contains(&tool.name.as_ref())))
            .collect()
    }
}

/// `--data-dir`, then `TERM_ORGANIZE_MCP_DATA`, then the shared app data directory.
pub fn resolve_mcp_data_dir(flag: Option<&Path>, mcp_env: Option<&str>) -> PathBuf {
    if let Some(dir) = flag {
        return dir.to_path_buf();
    }
    if let Some(dir) = mcp_env.map(str::trim).filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    termorganize_core::store::data_dir()
}

// Keep rmcp's Parameters<T> schema while tracking which argument failed.
// Deserializer messages and deeper path segments can contain client data.
#[derive(JsonSchema)]
#[schemars(transparent)]
struct Parameters<T>(T);

impl<S, T: DeserializeOwned> FromContextPart<ToolCallContext<'_, S>> for Parameters<T> {
    fn from_context_part(context: &mut ToolCallContext<S>) -> Result<Self, rmcp::ErrorData> {
        let arguments = Value::Object(context.arguments.take().unwrap_or_default());
        serde_path_to_error::deserialize(arguments)
            .map(Self)
            .map_err(|error| {
                let field = match error.path().iter().next() {
                    Some(Segment::Map { key }) => Some(Value::String(key.clone())),
                    _ => None,
                };
                rmcp::ErrorData::invalid_params("Invalid tool arguments.", field)
            })
    }
}

fn invalid_arguments(invalid: Option<&str>, missing: Option<&str>) -> CallToolResponse {
    let message = match (invalid, missing) {
        (Some(name), _) => format!("Invalid argument '{name}'. See its schema in tools/list."),
        (None, Some(name)) => format!("Missing required argument '{name}'."),
        (None, None) => "Check the required arguments and their types in tools/list.".into(),
    };
    finish(Err(ToolError::invalid(message))).into()
}

fn finish(result: Result<Value, ToolError>) -> CallToolResult {
    let failed = result.is_err();
    let mut body = match result {
        // The store supplies local paths and diagnostics, never plan text.
        // An account directory containing @ can look like an entire address.
        Err(error) if error.error == "storage_error" => {
            return CallToolResult::structured_error(error.to_value());
        }
        Err(error) => error.to_value(),
        Ok(value) => value,
    };
    // Free text in titles, plan labels and diagnostics can contain addresses
    // too. Filter before rmcp creates the text copy of structuredContent.
    redact_json_emails(&mut body);
    if failed {
        CallToolResult::structured_error(body)
    } else {
        CallToolResult::structured(body)
    }
}

#[tool_router]
impl TermOrganize {
    #[tool(
        description = "List bundled terms (Fall 2026 and Spring 2027).",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_terms(&self) -> CallToolResult {
        finish(Ok(tools::list_terms()))
    }

    #[tool(
        description = "Search courses in one bundled term. no_prerequisites and no_corequisites keep a course only when its details were loaded and that requisite was omitted. level is all, undergrad (course number below 5000), or grad (5000 and up), and it combines with the other filters. Course and section results include cps_only (true, false, or null when restrictions are not loaded).",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn search_courses(&self, Parameters(args): Parameters<tools::SearchArgs>) -> CallToolResult {
        finish(tools::search_courses(args))
    }

    #[tool(
        description = "Course details and every section in one bundled term.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn get_course(&self, Parameters(args): Parameters<tools::CourseArgs>) -> CallToolResult {
        finish(tools::get_course(args))
    }

    #[tool(
        description = "Report meeting clashes and unknown CRNs.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn check_schedule(&self, Parameters(args): Parameters<tools::CheckArgs>) -> CallToolResult {
        finish(tools::check_schedule(args))
    }

    #[tool(
        description = "Conflict-free section combinations, best first. A chosen CRN is the only section used for that course. The same course number may be repeated only when each copy has a different CRN.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn suggest_schedule(&self, Parameters(args): Parameters<tools::SuggestArgs>) -> CallToolResult {
        finish(tools::suggest_schedule(args))
    }

    #[tool(
        description = "Move courses across the terms already on a plan so sections exist and chosen CRNs do not overlap. A chosen CRN is kept. A pinned course stays put when the other term does not offer that section.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn reorganize_plan(
        &self,
        Parameters(args): Parameters<tools::ReorganizeArgs>,
    ) -> CallToolResult {
        finish(tools::reorganize_plan(&self.data_dir, args))
    }

    #[tool(
        description = "List saved degree plans: id, name, terms, updated time, and revision.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn list_plans(&self) -> CallToolResult {
        finish(tools::list_plans(&self.data_dir))
    }

    #[tool(
        description = "One saved degree plan, its sections, and validation. Omits the stored student name and student ID fields.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn get_plan(&self, Parameters(args): Parameters<tools::PlanIdArgs>) -> CallToolResult {
        finish(tools::get_plan(&self.data_dir, &args.plan_id))
    }

    #[tool(
        description = "Create a degree plan in the local Term Organize user file.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn create_plan(&self, Parameters(args): Parameters<tools::CreatePlanArgs>) -> CallToolResult {
        finish(tools::create_plan(&self.data_dir, args))
    }

    #[tool(
        description = "Rename a degree plan. Fails when expected_revision is stale.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn rename_plan(&self, Parameters(args): Parameters<tools::RenameArgs>) -> CallToolResult {
        finish(tools::rename_plan(&self.data_dir, args))
    }

    #[tool(
        description = "Add a catalog course to a term already on the plan. The same course may be added again, with or without a CRN. Optional credits sets the chosen value for a variable-credit course. validation.duplicates reports a repeated course.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn add_course(&self, Parameters(args): Parameters<tools::AddCourseArgs>) -> CallToolResult {
        finish(tools::add_course(&self.data_dir, args))
    }

    #[tool(
        description = "Remove a course from one term of a saved plan.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    fn remove_course(
        &self,
        Parameters(args): Parameters<tools::RemoveCourseArgs>,
    ) -> CallToolResult {
        finish(tools::remove_course(&self.data_dir, args))
    }

    #[tool(
        description = "Move a course from one term on the plan to another. The chosen CRN is left unchanged.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn move_course(&self, Parameters(args): Parameters<tools::MoveCourseArgs>) -> CallToolResult {
        finish(tools::move_course(&self.data_dir, args))
    }

    #[tool(
        description = "Choose a section CRN for a course already on the plan. This is the only tool that changes a chosen CRN. The same CRN cannot be selected twice.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn set_section(&self, Parameters(args): Parameters<tools::SetSectionArgs>) -> CallToolResult {
        finish(tools::set_section(&self.data_dir, args))
    }

    #[tool(
        description = "Set the chosen credits on one variable-credit degree-plan row. A CRN is required when that course is on the term more than once. Fixed-credit courses and values outside the range are invalid_argument.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            open_world_hint = false
        )
    )]
    fn set_credits(&self, Parameters(args): Parameters<tools::SetCreditsArgs>) -> CallToolResult {
        finish(tools::set_credits(&self.data_dir, args))
    }

    #[tool(
        description = "Run reorganize_plan on a saved degree plan and store the result.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    fn apply_reorganize(
        &self,
        Parameters(args): Parameters<tools::RevisionArgs>,
    ) -> CallToolResult {
        finish(tools::apply_reorganize(&self.data_dir, args))
    }

    #[tool(
        description = "Delete a degree plan. Requires confirm true and the current revision.",
        annotations(
            read_only_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    fn delete_plan(&self, Parameters(args): Parameters<tools::DeleteArgs>) -> CallToolResult {
        finish(tools::delete_plan(&self.data_dir, args))
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for TermOrganize {
    async fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::ListToolsResult, rmcp::ErrorData> {
        Ok(rmcp::model::ListToolsResult::with_all_items(
            self.tool_definitions(),
        ))
    }

    fn get_tool(&self, name: &str) -> Option<rmcp::model::Tool> {
        if self.read_only && WRITE_TOOLS.contains(&name) {
            return None;
        }
        self.tool_router.get(name).cloned()
    }

    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let name = request.name.as_ref();
        if self.read_only && WRITE_TOOLS.contains(&name) {
            return Ok(finish(Err(ToolError::read_only(
                "This server is running with --read-only, so write tools are not available.",
            )))
            .into());
        }
        let Some(tool) = self.tool_router.get(name) else {
            return Ok(finish(Err(ToolError::unknown_tool(
                "Unknown tool. See tools/list for available tools.",
            )))
            .into());
        };
        // A missing field has no path in the input. Remember the schema's
        // first absent required field before the router takes the arguments.
        let schema = &tool.input_schema;
        let missing = schema
            .get("required")
            .and_then(Value::as_array)
            .and_then(|keys| {
                keys.iter().filter_map(Value::as_str).find(|&key| {
                    !request
                        .arguments
                        .as_ref()
                        .is_some_and(|args| args.contains_key(key))
                })
            });
        let context = ToolCallContext::new(self, request, context);
        match self.tool_router.call(context).await {
            // Our own errors are structured. rmcp can report a schema
            // mismatch as either a text-only error or INVALID_PARAMS.
            Ok(CallToolResponse::Complete(result))
                if result.is_error == Some(true) && result.structured_content.is_none() =>
            {
                Ok(invalid_arguments(None, missing))
            }
            Err(error) if error.code == rmcp::model::ErrorCode::INVALID_PARAMS => {
                // Only expose names declared by this tool, never arbitrary keys.
                let field = error.data.as_ref().and_then(Value::as_str).filter(|&name| {
                    schema
                        .get("properties")
                        .is_some_and(|props| props.get(name).is_some())
                });
                Ok(invalid_arguments(field, missing))
            }
            other => other,
        }
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("term-organize", env!("CARGO_PKG_VERSION"))
                    .with_title("Term Organize")
                    .with_description(INSTRUCTIONS),
            )
            .with_instructions(INSTRUCTIONS)
            .with_protocol_version(ProtocolVersion::V_2025_06_18)
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(&[ProtocolVersion::V_2025_06_18])
    }
}
