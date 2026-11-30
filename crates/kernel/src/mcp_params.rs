//! The workspace parameters of the AI tools (round 19, D448). In the core so the policy table can list them whether or
//! not this build has the `mcp` module (stage 4 §16.5); the MCP settings page shows them, not the config tree labels.

/// Round 19 (D448): what the kernel lets an AI client do (the AI tools module reads them).
pub const MCP_ENABLED: &str = "mcp.enabled";
pub const MCP_RATE: &str = "mcp.rate_per_minute";
pub const MCP_MAX_ROWS: &str = "mcp.max_rows";
pub const MCP_FREE_QUERY: &str = "mcp.allow_free_query";
pub const MCP_ENV: &str = "mcp.env";
/// D487 §29: whether an AI client may propose changes (it never writes them; off until the user turns it on).
pub const MCP_PROPOSE: &str = "mcp.allow_proposals";
