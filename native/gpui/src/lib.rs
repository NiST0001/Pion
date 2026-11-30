//! Preserved native protocol, ownership and pure data models.
//! The current development window renders only a background.
pub mod activation;
pub mod agent_wire;
pub mod native_clipboard;
pub mod agent_client;
mod clipboard_transfer;
pub mod read_only_owner;
pub mod chat_state;
pub mod history_projection;
pub mod private_preview;
mod history_user_images;
pub mod turn_file_changes;
pub mod history_index;
pub mod history_browser;
pub mod live_projection;
pub mod tool_activity;
pub mod tool_images;
pub mod conversation_time;
pub mod theme;
pub mod p4_auth;
pub mod jpeg_preview_worker;
pub mod svg_source;
pub mod image_reference;
pub mod image_attachment;
pub mod draft_persistence;
pub mod native_paths;
pub mod conversation_state;
pub mod business_wire;
pub mod p4_tasks;
pub mod p4_models;
pub mod p4_capabilities;
pub mod p4_git;
pub mod p4_verification;
pub mod p4_usage;
pub mod p6_system;
pub mod terminal_grid;
#[expect(dead_code, reason = "P6 VT state awaits the glass terminal view and PTY consumer")]
pub mod p6_terminal_state;
pub mod p7_display;
pub mod p7_dock;
pub mod p7_display_collections;
#[expect(dead_code, reason = "Pending permission and question quick-jump awaits its glass workspace consumer")]
pub mod pending_navigation;
#[expect(dead_code, reason = "Native slash-command receipt handling awaits glass workbench wiring")]
pub mod native_command_intent;
