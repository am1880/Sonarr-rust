//! Services for the `import_lists` feature area.

use crate::app::AppContext;
use crate::services::commands::HandlerRegistry;

/// Registers this area's command handlers.
pub fn register_handlers(_registry: &mut HandlerRegistry) {}

/// Start-up work for this area (event subscriptions, seeding).
pub async fn start(_ctx: &AppContext) {}
