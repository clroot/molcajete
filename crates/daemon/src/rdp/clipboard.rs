//! Text clipboard over the CLIPRDR static virtual channel.
//!
//! IronRDP's [`Cliprdr`](ironrdp_cliprdr::Cliprdr) calls the backend
//! synchronously while it processes channel data. The backend therefore only
//! records what has to happen ([`Action`]s); the session loop drains them
//! after each call into the active stage, turns them into channel messages
//! and forwards remote text to the Guacamole client.
//!
//! CLIPRDR's text formats end lines with CRLF, as Windows' clipboard does,
//! while the browser's clipboard uses LF. The backend converts line breaks
//! in both directions as [`LineEndings`] says (`normalize-clipboard`).

use ironrdp_cliprdr::Client;
use ironrdp_cliprdr::backend::CliprdrBackend;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    OwnedFormatDataResponse,
};
use ironrdp_cliprdr::{CliprdrClient, CliprdrSvcMessages};
use ironrdp_pdu::PduResult;

/// Something the session loop has to do on behalf of the backend.
#[derive(Debug)]
pub enum Action {
    /// Announce the formats of the local (Guacamole) clipboard.
    Advertise(Vec<ClipboardFormat>),
    /// Ask the server for its clipboard contents in this format.
    Request(ClipboardFormatId),
    /// Answer a data request of the server.
    Respond(OwnedFormatDataResponse),
    /// Text copied on the remote desktop, for the Guacamole client.
    RemoteText(String),
}

/// Line breaks of clipboard text, set by `normalize-clipboard` (guacd's
/// name and values).
///
/// CRLF, and a CR or LF on its own, each count as one line break, as in
/// HTML's newline normalization and in FreeRDP's clipboard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LineEndings {
    /// `preserve`: text passes unchanged in both directions. guacd's
    /// default.
    Preserve,
    /// `unix`: line breaks become LF in both directions.
    Unix,
    /// `windows`, the default: line breaks become CRLF for the server, as
    /// CLIPRDR's text formats have them, and LF for the Guacamole client.
    #[default]
    Windows,
}

impl LineEndings {
    /// Reads `normalize-clipboard`; a missing or unknown value is the
    /// default.
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("preserve") => Self::Preserve,
            Some("unix") => Self::Unix,
            _ => Self::Windows,
        }
    }

    /// Text from the Guacamole client, with the line breaks the server
    /// gets.
    pub fn for_server(self, text: String) -> String {
        match self {
            Self::Preserve => text,
            Self::Unix => replace_line_breaks(text, "\n"),
            Self::Windows => replace_line_breaks(text, "\r\n"),
        }
    }

    /// Text from the server, with the line breaks the Guacamole client
    /// gets.
    pub fn for_client(self, text: String) -> String {
        match self {
            Self::Preserve => text,
            Self::Unix | Self::Windows => replace_line_breaks(text, "\n"),
        }
    }
}

/// Replaces every line break (CRLF, or a CR or LF on its own) with
/// `line_break`. Text whose line breaks are all `line_break` already comes
/// back as it is, without a copy.
fn replace_line_breaks(text: String, line_break: &str) -> String {
    let mut replaced = String::new();
    // End of the part of `text` that is in `replaced`; 0 until the first
    // line break that has to change.
    let mut copied = 0;
    let mut next = 0;
    // CR and LF are ASCII, so every index here is a character boundary.
    while let Some(offset) = text[next..].find(['\r', '\n']) {
        let start = next + offset;
        let end = if text[start..].starts_with("\r\n") {
            start + 2
        } else {
            start + 1
        };
        if &text[start..end] != line_break {
            if copied == 0 {
                replaced.reserve(text.len());
            }
            replaced.push_str(&text[copied..start]);
            replaced.push_str(line_break);
            copied = end;
        }
        next = end;
    }
    if copied == 0 {
        return text;
    }
    replaced.push_str(&text[copied..]);
    replaced
}

/// Clipboard backend bridging CLIPRDR and the Guacamole clipboard.
#[derive(Debug, Default)]
pub struct GuacClipboard {
    /// Latest text received from the Guacamole client, with the line
    /// breaks the server gets.
    local_text: Option<String>,
    /// Format of the outstanding data request, to decode the response.
    requested: Option<ClipboardFormatId>,
    /// Whether remote clipboard contents may be fetched (`disable-copy`).
    fetch_remote: bool,
    /// Line breaks of the text in either direction.
    line_endings: LineEndings,
    /// Whether the channel finished its initialization.
    ready: bool,
    actions: Vec<Action>,
}

ironrdp_core::impl_as_any!(GuacClipboard);

impl GuacClipboard {
    pub fn new(fetch_remote: bool, line_endings: LineEndings) -> Self {
        Self {
            fetch_remote,
            line_endings,
            ..Self::default()
        }
    }

    /// Takes the pending actions.
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    /// Stores new local text and, once the channel is up, announces it to
    /// the server (which then requests the data when it needs it).
    pub fn set_local_text(&mut self, text: String) {
        self.local_text = Some(self.line_endings.for_server(text));
        if self.ready {
            self.actions.push(Action::Advertise(self.local_formats()));
        }
    }

    fn local_formats(&self) -> Vec<ClipboardFormat> {
        match self.local_text {
            Some(_) => vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)],
            None => Vec::new(),
        }
    }
}

/// Text format to request among those offered by the server.
fn preferred_text_format(formats: &[ClipboardFormat]) -> Option<ClipboardFormatId> {
    [
        ClipboardFormatId::CF_UNICODETEXT,
        ClipboardFormatId::CF_TEXT,
    ]
    .into_iter()
    .find(|wanted| formats.iter().any(|f| f.id() == *wanted))
}

impl CliprdrBackend for GuacClipboard {
    fn temporary_directory(&self) -> &str {
        ".cliprdr"
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        // Text only: long format names are needed by most servers, files
        // and locking are not used.
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }

    fn on_ready(&mut self) {
        self.ready = true;
    }

    fn on_request_format_list(&mut self) {
        // Completes the channel initialization (even with no formats).
        self.actions.push(Action::Advertise(self.local_formats()));
    }

    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}

    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        if !self.fetch_remote {
            return;
        }
        if let Some(format) = preferred_text_format(available_formats) {
            self.requested = Some(format);
            self.actions.push(Action::Request(format));
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let response = match (&self.local_text, request.format) {
            (Some(text), ClipboardFormatId::CF_UNICODETEXT) => {
                OwnedFormatDataResponse::new_unicode_string(text)
            }
            (Some(text), ClipboardFormatId::CF_TEXT) => OwnedFormatDataResponse::new_string(text),
            _ => OwnedFormatDataResponse::new_error(),
        };
        self.actions.push(Action::Respond(response));
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        let Some(format) = self.requested.take() else {
            return;
        };
        if response.is_error() {
            return;
        }
        let text = if format == ClipboardFormatId::CF_UNICODETEXT {
            response.to_unicode_string()
        } else {
            response.to_string()
        };
        if let Ok(text) = text {
            let text = self.line_endings.for_client(text);
            self.actions.push(Action::RemoteText(text));
        }
    }

    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _: LockDataId) {}

    fn on_unlock(&mut self, _: LockDataId) {}
}

/// Converts backend actions into channel messages, collecting remote text.
pub fn messages_for(
    cliprdr: &mut CliprdrClient,
    actions: Vec<Action>,
    remote_text: &mut Option<String>,
) -> PduResult<Vec<CliprdrSvcMessages<Client>>> {
    let mut messages = Vec::new();
    for action in actions {
        match action {
            Action::Advertise(formats) => messages.push(cliprdr.initiate_copy(&formats)?),
            Action::Request(format) => messages.push(cliprdr.initiate_paste(format)?),
            Action::Respond(response) => messages.push(cliprdr.submit_format_data(response)?),
            Action::RemoteText(text) => *remote_text = Some(text),
        }
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unicode() -> ClipboardFormat {
        ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)
    }

    #[test]
    fn initialization_advertises_local_text() {
        let mut cb = GuacClipboard::new(true, LineEndings::default());
        cb.on_request_format_list();
        assert!(matches!(&cb.take_actions()[..], [Action::Advertise(f)] if f.is_empty()));
        cb.set_local_text("hi".into());
        cb.on_request_format_list();
        assert!(
            matches!(&cb.take_actions()[..], [Action::Advertise(f)] if f[0].id() == ClipboardFormatId::CF_UNICODETEXT)
        );
    }

    #[test]
    fn local_text_is_advertised_once_ready() {
        let mut cb = GuacClipboard::new(true, LineEndings::default());
        // Before initialization completes, the text is only stored.
        cb.set_local_text("early".into());
        assert!(cb.take_actions().is_empty());
        cb.on_ready();
        cb.set_local_text("later".into());
        assert!(matches!(&cb.take_actions()[..], [Action::Advertise(f)] if f.len() == 1));
    }

    #[test]
    fn remote_copy_fetches_text() {
        let mut cb = GuacClipboard::new(true, LineEndings::default());
        let formats = [ClipboardFormat::new(ClipboardFormatId::CF_TEXT), unicode()];
        cb.on_remote_copy(&formats);
        assert!(matches!(
            &cb.take_actions()[..],
            [Action::Request(ClipboardFormatId::CF_UNICODETEXT)]
        ));
        cb.on_format_data_response(FormatDataResponse::new_unicode_string("안녕\nworld"));
        match &cb.take_actions()[..] {
            [Action::RemoteText(text)] => assert_eq!(text, "안녕\nworld"),
            other => panic!("unexpected actions: {other:?}"),
        }
        // Images and other formats are ignored.
        cb.on_remote_copy(&[ClipboardFormat::new(ClipboardFormatId::CF_DIB)]);
        assert!(cb.take_actions().is_empty());
    }

    #[test]
    fn ansi_text_is_decoded_too() {
        let mut cb = GuacClipboard::new(true, LineEndings::default());
        cb.on_remote_copy(&[ClipboardFormat::new(ClipboardFormatId::CF_TEXT)]);
        cb.take_actions();
        cb.on_format_data_response(FormatDataResponse::new_string("plain"));
        assert!(matches!(&cb.take_actions()[..], [Action::RemoteText(t)] if t == "plain"));
    }

    #[test]
    fn disable_copy_never_fetches() {
        let mut cb = GuacClipboard::new(false, LineEndings::default());
        cb.on_remote_copy(&[unicode()]);
        assert!(cb.take_actions().is_empty());
    }

    #[test]
    fn data_requests_are_answered_from_local_text() {
        let mut cb = GuacClipboard::new(true, LineEndings::default());
        cb.on_format_data_request(FormatDataRequest {
            format: ClipboardFormatId::CF_UNICODETEXT,
        });
        assert!(matches!(&cb.take_actions()[..], [Action::Respond(r)] if r.is_error()));
        cb.set_local_text("héllo".into());
        cb.on_format_data_request(FormatDataRequest {
            format: ClipboardFormatId::CF_UNICODETEXT,
        });
        match &cb.take_actions()[..] {
            [Action::Respond(r)] => assert_eq!(r.to_unicode_string().unwrap(), "héllo"),
            other => panic!("unexpected actions: {other:?}"),
        }
    }

    #[test]
    fn unrequested_or_failed_responses_are_dropped() {
        let mut cb = GuacClipboard::new(true, LineEndings::default());
        cb.on_format_data_response(FormatDataResponse::new_unicode_string("x"));
        assert!(cb.take_actions().is_empty());
        cb.on_remote_copy(&[unicode()]);
        cb.take_actions();
        cb.on_format_data_response(FormatDataResponse::new_error());
        assert!(cb.take_actions().is_empty());
    }

    /// Text from the browser as the server gets it, by default.
    fn for_server(text: &str) -> String {
        LineEndings::default().for_server(text.to_owned())
    }

    /// Text from the server as the browser gets it, by default.
    fn for_client(text: &str) -> String {
        LineEndings::default().for_client(text.to_owned())
    }

    #[test]
    fn line_breaks_become_crlf_for_the_server() {
        assert_eq!(for_server("line1\nline2\nline3"), "line1\r\nline2\r\nline3");
        // CRLFs stay as they are, not doubled.
        assert_eq!(for_server("a\r\nb\r\nc"), "a\r\nb\r\nc");
        assert_eq!(for_server("a\nb\r\nc\nd"), "a\r\nb\r\nc\r\nd");
        // A CR on its own is a line break of its own.
        assert_eq!(for_server("a\rb"), "a\r\nb");
        assert_eq!(for_server("a\r\r\nb"), "a\r\n\r\nb");
        assert_eq!(for_server("a\n\rb"), "a\r\n\r\nb");
        assert_eq!(for_server("end\n"), "end\r\n");
        assert_eq!(for_server("\nstart\n\n"), "\r\nstart\r\n\r\n");
        assert_eq!(for_server("\r"), "\r\n");
        assert_eq!(for_server(""), "");
        assert_eq!(for_server("one line"), "one line");
        assert_eq!(for_server("안녕\n세상\ré😀\n"), "안녕\r\n세상\r\né😀\r\n");
    }

    #[test]
    fn line_breaks_become_lf_for_the_client() {
        assert_eq!(for_client("win1\r\nwin2\r\nwin3"), "win1\nwin2\nwin3");
        assert_eq!(for_client("a\nb\r\nc"), "a\nb\nc");
        assert_eq!(for_client("a\rb"), "a\nb");
        assert_eq!(for_client("a\r\r\nb"), "a\n\nb");
        assert_eq!(for_client("end\r\n"), "end\n");
        assert_eq!(for_client("\r\nstart\r\n\r\n"), "\nstart\n\n");
        assert_eq!(for_client("\r"), "\n");
        assert_eq!(for_client(""), "");
        assert_eq!(for_client("one line"), "one line");
        assert_eq!(for_client("안녕\r\n世界\r🇰🇷\r\n"), "안녕\n世界\n🇰🇷\n");
    }

    #[test]
    fn copying_back_and_forth_keeps_the_text() {
        for text in ["a\r\nb", "\r\n\r\na\r\n", "", "x"] {
            assert_eq!(for_server(&for_client(text)), text);
        }
        for text in ["a\nb", "\n\na\n", "", "x"] {
            assert_eq!(for_client(&for_server(text)), text);
        }
    }

    #[test]
    fn text_with_the_right_line_breaks_is_not_copied() {
        let text = String::from("a\r\nb\r\n");
        let data = text.as_ptr();
        let kept = LineEndings::default().for_server(text);
        assert_eq!(kept.as_ptr(), data);
        let text = String::from("a\nb\n");
        let data = text.as_ptr();
        let kept = LineEndings::default().for_client(text);
        assert_eq!(kept.as_ptr(), data);
    }

    #[test]
    fn unix_and_preserve_line_endings() {
        let unix = LineEndings::Unix;
        assert_eq!(unix.for_server("a\r\nb\rc\n".into()), "a\nb\nc\n");
        assert_eq!(unix.for_client("a\r\nb\rc\n".into()), "a\nb\nc\n");
        let preserve = LineEndings::Preserve;
        assert_eq!(preserve.for_server("a\nb\r\nc\r".into()), "a\nb\r\nc\r");
        assert_eq!(preserve.for_client("a\nb\r\nc\r".into()), "a\nb\r\nc\r");
    }

    #[test]
    fn normalize_clipboard_values() {
        assert_eq!(LineEndings::parse(None), LineEndings::Windows);
        assert_eq!(LineEndings::parse(Some("windows")), LineEndings::Windows);
        assert_eq!(LineEndings::parse(Some("unix")), LineEndings::Unix);
        assert_eq!(LineEndings::parse(Some("preserve")), LineEndings::Preserve);
        assert_eq!(LineEndings::parse(Some("mac")), LineEndings::Windows);
    }

    #[test]
    fn browser_text_reaches_the_server_with_crlf() {
        let mut cb = GuacClipboard::new(true, LineEndings::default());
        cb.set_local_text("line1\nline2\nline3".into());
        for format in [
            ClipboardFormatId::CF_UNICODETEXT,
            ClipboardFormatId::CF_TEXT,
        ] {
            cb.on_format_data_request(FormatDataRequest { format });
            let text = match &cb.take_actions()[..] {
                [Action::Respond(r)] if format == ClipboardFormatId::CF_TEXT => r.to_string(),
                [Action::Respond(r)] => r.to_unicode_string(),
                other => panic!("unexpected actions: {other:?}"),
            };
            assert_eq!(text.unwrap(), "line1\r\nline2\r\nline3", "{format:?}");
        }
    }

    #[test]
    fn server_text_reaches_the_client_with_lf() {
        let text = "win1\r\nwin2\r\nwin3";
        for (format, response) in [
            (
                ClipboardFormatId::CF_UNICODETEXT,
                FormatDataResponse::new_unicode_string(text),
            ),
            (
                ClipboardFormatId::CF_TEXT,
                FormatDataResponse::new_string(text),
            ),
        ] {
            let mut cb = GuacClipboard::new(true, LineEndings::default());
            cb.on_remote_copy(&[ClipboardFormat::new(format)]);
            cb.take_actions();
            cb.on_format_data_response(response);
            match &cb.take_actions()[..] {
                [Action::RemoteText(text)] => assert_eq!(text, "win1\nwin2\nwin3", "{format:?}"),
                other => panic!("unexpected actions: {other:?}"),
            }
        }
    }

    #[test]
    fn preserve_passes_text_unchanged() {
        let mut cb = GuacClipboard::new(true, LineEndings::Preserve);
        cb.set_local_text("a\nb".into());
        cb.on_format_data_request(FormatDataRequest {
            format: ClipboardFormatId::CF_UNICODETEXT,
        });
        match &cb.take_actions()[..] {
            [Action::Respond(r)] => assert_eq!(r.to_unicode_string().unwrap(), "a\nb"),
            other => panic!("unexpected actions: {other:?}"),
        }
        cb.on_remote_copy(&[unicode()]);
        cb.take_actions();
        cb.on_format_data_response(FormatDataResponse::new_unicode_string("c\r\nd"));
        assert!(matches!(&cb.take_actions()[..], [Action::RemoteText(t)] if t == "c\r\nd"));
    }
}
