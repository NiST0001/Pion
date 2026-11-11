//! Native headless protocol and explicit read-only process transport.
pub mod agent_wire;
pub mod native_clipboard;
pub mod agent_client;
pub mod read_only_owner;
pub mod chat_state;
pub mod history_projection;
pub mod history_index;
pub mod history_browser;
pub mod live_projection;
pub mod conversation_time;
pub mod theme;
pub mod p4_auth;
pub mod jpeg_preview_worker;
// session_drag.rs is registered by p4_sessions.rs: it uses that UI module's
// private drag/member types and remains outside this headless library.
pub mod image_reference;
pub mod draft_persistence;
