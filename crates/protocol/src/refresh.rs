//! Refresh requests, between molcajete-client and molcajeted: a client
//! that lost what it had drawn asks for the whole screen again.
//!
//! ```text
//! client -> server   refresh;
//! ```
//!
//! - The browser may take a client's WebGL context away at any time (a GPU
//!   reset, a driver update, too little GPU memory), and every layer lives
//!   in a texture of that context. When the browser gives the context back,
//!   the layers are empty, and the client sends `refresh`.
//! - The server sends the whole screen in its next frame, and the cursor,
//!   as to a client that resumed the session. A video stream ends, since
//!   its layer is lost too; the area becomes video again once it is busy.
//!   Frames already on their way are still acknowledged as usual.
//! - There is no handshake. Stock guacd ignores an instruction it does not
//!   know, so a client of guacd gets the screen back only as the remote
//!   side redraws it. The gateway passes it through unchanged.

use crate::InstructionBuilder;

/// Opcode of the request.
pub const OPCODE: &str = "refresh";

/// The request, as a client sends it.
pub fn request() -> String {
    InstructionBuilder::new(OPCODE).finish()
}
