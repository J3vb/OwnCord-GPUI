// Modified for OwnCord-GPUI (see patches/README.md): files copied in a file manager
// are read, then text; a picture is read beside the UI thread with more patience
// (`Clipboard::offered_picture`). A copied picture is offered to other programs, in
// pieces when it is large (`Clipboard::set_item`).

/*
 * Copyright 2022 - 2025 Zed Industries, Inc.
 * License: Apache-2.0
 * See LICENSE-APACHE for complete license terms
 *
 * Adapted from the x11 submodule of the arboard project https://github.com/1Password/arboard
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 * Copyright 2022 The Arboard contributors
 *
 * The project to which this file belongs is licensed under either of
 * the Apache 2.0 or the MIT license at the licensee's choice. The terms
 * and conditions of the chosen license apply to this file.
 */

// More info about using the clipboard on X11:
// https://tronche.com/gui/x/icccm/sec-2.html#s-2.6
// https://freedesktop.org/wiki/ClipboardManager/

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::hash_map::Entry,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::JoinHandle,
    thread_local,
    time::{Duration, Instant},
};

use parking_lot::{Condvar, Mutex, MutexGuard, RwLock};
use x11rb::{
    COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, NONE,
    connection::Connection,
    protocol::{
        Event,
        xproto::{
            Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property,
            PropertyNotifyEvent, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
            SelectionRequestEvent, Time, WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use super::clipboard_pieces::{self, Transfers};
use crate::linux::platform::{COPIED_FILES_MIME_TYPES, copied_files};
use crate::linux::{OfferedPicture, PICTURE_LIMIT, PICTURE_PATIENCE, copied_picture};
use gpui::{ClipboardItem, ImageFormat};
use gpui_util::collections::FxHashMap;
use strum::IntoEnumIterator;

type Result<T, E = Error> = std::result::Result<T, E>;

static CLIPBOARD: Mutex<Option<GlobalClipboard>> = parking_lot::const_mutex(None);

x11rb::atom_manager! {
    pub Atoms: AtomCookies {
        CLIPBOARD,
        PRIMARY,
        SECONDARY,

        CLIPBOARD_MANAGER,
        SAVE_TARGETS,
        TARGETS,
        ATOM,
        INCR,

        UTF8_STRING,
        UTF8_MIME_0: b"text/plain;charset=utf-8",
        UTF8_MIME_1: b"text/plain;charset=UTF-8",
        // Text in ISO Latin-1 encoding
        // See: https://tronche.com/gui/x/icccm/sec-2.html#s-2.6.2
        STRING,
        // Text in unknown encoding
        // See: https://tronche.com/gui/x/icccm/sec-2.html#s-2.6.2
        TEXT,
        TEXT_MIME_UNKNOWN: b"text/plain",

        // HTML: b"text/html",
        // URI_LIST: b"text/uri-list",

        PNG__MIME: ImageFormat::mime_type(ImageFormat::Png ).as_bytes(),
        JPEG_MIME: ImageFormat::mime_type(ImageFormat::Jpeg).as_bytes(),
        WEBP_MIME: ImageFormat::mime_type(ImageFormat::Webp).as_bytes(),
        GIF__MIME: ImageFormat::mime_type(ImageFormat::Gif ).as_bytes(),
        SVG__MIME: ImageFormat::mime_type(ImageFormat::Svg ).as_bytes(),
        BMP__MIME: ImageFormat::mime_type(ImageFormat::Bmp ).as_bytes(),
        TIFF_MIME: ImageFormat::mime_type(ImageFormat::Tiff).as_bytes(),
        ICO__MIME: ImageFormat::mime_type(ImageFormat::Ico ).as_bytes(),
        PNM__MIME: ImageFormat::mime_type(ImageFormat::Pnm ).as_bytes(),

        GNOME_FILES: COPIED_FILES_MIME_TYPES[0].as_bytes(),
        MATE_FILES: COPIED_FILES_MIME_TYPES[1].as_bytes(),
        KDE_FILES: COPIED_FILES_MIME_TYPES[2].as_bytes(),

        // This is just some random name for the property on our window, into which
        // the clipboard owner writes the data we requested.
        ARBOARD_CLIPBOARD,
    }
}

thread_local! {
    static ATOM_NAME_CACHE: RefCell<FxHashMap<Atom, &'static str>> = Default::default();
}

// Some clipboard items, like images, may take a very long time to produce a
// `SelectionNotify`. Multiple seconds long.
const LONG_TIMEOUT_DUR: Duration = Duration::from_millis(4000);
const SHORT_TIMEOUT_DUR: Duration = Duration::from_millis(10);
/// The most a closing app waits for the clipboard manager.
const LONGEST_HANDOVER: Duration = Duration::from_secs(2);

/// How long the owner of the clipboard may take, and how much it may hand over.
#[derive(Clone, Copy)]
struct Patience<'a> {
    answer_by: Instant,
    /// Between two pieces of contents that come in pieces.
    next_piece: Duration,
    largest: usize,
    /// Whether somebody still waits for the contents.
    wanted: &'a dyn Fn() -> bool,
}

impl<'a> Patience<'a> {
    /// The UI thread waits: one wait for all that is asked with it.
    fn for_text() -> Self {
        Self {
            answer_by: Instant::now() + LONG_TIMEOUT_DUR,
            next_piece: SHORT_TIMEOUT_DUR,
            largest: PICTURE_LIMIT,
            wanted: &|| true,
        }
    }

    fn for_picture(wanted: &'a dyn Fn() -> bool) -> Self {
        Self {
            answer_by: Instant::now() + PICTURE_PATIENCE,
            next_piece: PICTURE_PATIENCE,
            largest: PICTURE_LIMIT,
            wanted,
        }
    }

    /// How much of a property is read, in units of four bytes: enough for
    /// [`Self::check_size`] to see that there is more.
    fn property_units(&self) -> u32 {
        u32::try_from(self.largest / 4 + 1).map_or(u32::MAX / 4, |units| units.min(u32::MAX / 4))
    }

    fn check_size(&self, bytes: usize) -> Result<()> {
        if bytes > self.largest {
            return Err(Error::unknown("the clipboard holds too much"));
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ManagerHandoverState {
    Idle,
    InProgress,
    Finished,
}

struct GlobalClipboard {
    inner: Arc<Inner>,

    /// Join handle to the thread which serves selection requests.
    server_handle: JoinHandle<()>,
}

struct XContext {
    conn: RustConnection,
    win_id: u32,
}

struct Inner {
    /// The X display every clipboard connection uses.
    display: String,
    /// The context for the thread which serves clipboard read
    /// requests coming to us.
    server: XContext,
    atoms: Atoms,

    clipboard: Selection,
    primary: Selection,
    secondary: Selection,

    handover_state: Mutex<ManagerHandoverState>,
    handover_cv: Condvar,
    /// Counts the requests served, to see that a handover still moves.
    served: AtomicUsize,

    serve_stopped: AtomicBool,
}

impl XContext {
    fn new(display: &str) -> Result<Self> {
        // create a new connection to an X11 server
        let (conn, screen_num): (RustConnection, _) = RustConnection::connect(Some(display))
            .map_err(|_| {
                Error::unknown("X11 server connection timed out because it was unreachable")
            })?;
        let screen = conn
            .setup()
            .roots
            .get(screen_num)
            .ok_or(Error::unknown("no screen found"))?;
        let win_id = conn.generate_id().map_err(into_unknown)?;

        let event_mask =
            // Just in case that some program reports SelectionNotify events
            // with XCB_EVENT_MASK_PROPERTY_CHANGE mask.
            EventMask::PROPERTY_CHANGE |
            // To receive DestroyNotify event and stop the message loop.
            EventMask::STRUCTURE_NOTIFY;
        // create the window
        conn.create_window(
            // copy as much as possible from the parent, because no other specific input is needed
            COPY_DEPTH_FROM_PARENT,
            win_id,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::COPY_FROM_PARENT,
            COPY_FROM_PARENT,
            // don't subscribe to any special events because we are requesting everything we need ourselves
            &CreateWindowAux::new().event_mask(event_mask),
        )
        .map_err(into_unknown)?;
        conn.flush().map_err(into_unknown)?;

        Ok(Self { conn, win_id })
    }
}

#[derive(Default)]
struct Selection {
    data: RwLock<Option<Vec<ClipboardData>>>,
    /// The formats another program answered to the last read; empty when it did
    /// not answer.
    offered: Mutex<Vec<Atom>>,
    /// Mutex around nothing to use with the below condvar.
    mutex: Mutex<()>,
    /// A condvar that is notified when the contents of this clipboard are changed.
    ///
    /// This is associated with `Self::mutex`.
    data_changed: Condvar,
}

#[derive(Debug, Clone)]
struct ClipboardData {
    bytes: Vec<u8>,

    /// The atom representing the format in which the data is encoded.
    format: Atom,
}

enum ReadSelNotifyResult {
    GotData(ClipboardData),
    IncrStarted,
    EventNotRecognized,
}

impl Inner {
    fn new(display: &str) -> Result<Self> {
        let server = XContext::new(display)?;
        let atoms = Atoms::new(&server.conn)
            .map_err(into_unknown)?
            .reply()
            .map_err(into_unknown)?;

        Ok(Self {
            display: display.to_owned(),
            server,
            atoms,
            clipboard: Selection::default(),
            primary: Selection::default(),
            secondary: Selection::default(),
            handover_state: Mutex::new(ManagerHandoverState::Idle),
            handover_cv: Condvar::new(),
            served: AtomicUsize::new(0),
            serve_stopped: AtomicBool::new(false),
        })
    }

    fn write(
        &self,
        data: Vec<ClipboardData>,
        selection: ClipboardKind,
        wait: WaitConfig,
    ) -> Result<()> {
        if self.serve_stopped.load(Ordering::Relaxed) {
            return Err(Error::unknown(
                "The clipboard handler thread seems to have stopped. Logging messages may reveal the cause. (See the `log` crate.)",
            ));
        }

        let server_win = self.server.win_id;

        // ICCCM version 2, section 2.6.1.3 states that we should re-assert ownership whenever data
        // changes.
        self.server
            .conn
            .set_selection_owner(server_win, self.atom_of(selection), Time::CURRENT_TIME)
            .map_err(|_| Error::ClipboardOccupied)?;

        self.server.conn.flush().map_err(into_unknown)?;

        // Just setting the data, and the `serve_requests` will take care of the rest.
        let selection = self.selection_of(selection);
        let mut data_guard = selection.data.write();
        *data_guard = Some(data);

        // Lock the mutex to both ensure that no wakers of `data_changed` can wake us between
        // dropping the `data_guard` and calling `wait[_for]` and that we don't we wake other
        // threads in that position.
        let mut guard = selection.mutex.lock();

        // Notify any existing waiting threads that we have changed the data in the selection.
        // It is important that the mutex is locked to prevent this notification getting lost.
        selection.data_changed.notify_all();

        match wait {
            WaitConfig::None => {}
            WaitConfig::Forever => {
                drop(data_guard);
                selection.data_changed.wait(&mut guard);
            }
            WaitConfig::Until(deadline) => {
                drop(data_guard);
                selection.data_changed.wait_until(&mut guard, deadline);
            }
        }

        Ok(())
    }

    /// `formats` must be a slice of atoms, where each atom represents a target format.
    /// The first format from `formats`, which the clipboard owner supports will be the
    /// format of the return value.
    fn read(&self, formats: &[Atom], selection: ClipboardKind) -> Result<ClipboardData> {
        let offered = &self.selection_of(selection).offered;
        offered.lock().clear();

        // if we are the current owner, we can get the current clipboard ourselves
        if self.is_owner(selection)? {
            let data = self.selection_of(selection).data.read();
            if let Some(data_list) = &*data {
                for data in data_list {
                    for format in formats {
                        if *format == data.format {
                            return Ok(data.clone());
                        }
                    }
                }
            }
            return Err(Error::ContentNotAvailable);
        }
        let reader = XContext::new(&self.display)?;

        let patience = Patience::for_text();
        let available_formats = self.available_formats(&reader, selection, patience)?;
        offered.lock().clone_from(&available_formats);
        let highest_precedence_format = formats
            .iter()
            .find(|format| available_formats.contains(format));
        if highest_precedence_format.is_none() && !available_formats.is_empty() {
            // Asking for each format all the same would take a picture for a
            // text: some programs answer every request with what they have.
            return Err(Error::ContentNotAvailable);
        }

        if let Some(&format) = highest_precedence_format {
            let data = self.read_single(&reader, selection, format, patience)?;
            if !formats.contains(&data.format) {
                // This shouldn't happen since the format is from the TARGETS list.
                log::trace!(
                    "Conversion to {} responded with {} which is not supported",
                    self.atom_name(format),
                    self.atom_name(data.format),
                );
                return Err(Error::ConversionFailure);
            }
            return Ok(data);
        }

        log::trace!("Falling back on attempting to convert clipboard to each format.");
        for format in formats {
            match self.read_single(&reader, selection, *format, patience) {
                Ok(data) => {
                    if formats.contains(&data.format) {
                        return Ok(data);
                    } else {
                        log::trace!(
                            "Conversion to {} responded with {} which is not supported",
                            self.atom_name(*format),
                            self.atom_name(data.format),
                        );
                        continue;
                    }
                }
                Err(Error::ContentNotAvailable) => {
                    continue;
                }
                Err(e) => {
                    log::trace!("Conversion to {} failed: {}", self.atom_name(*format), e);
                    return Err(e);
                }
            }
        }
        log::trace!("All conversions to supported formats failed.");
        Err(Error::ContentNotAvailable)
    }

    /// What the owner of the clipboard offers; empty when it cannot say.
    ///
    /// # Errors
    ///
    /// [`Error::TimedOut`]: it does not answer, so asking for contents would
    /// only be another wait.
    fn available_formats(
        &self,
        reader: &XContext,
        selection: ClipboardKind,
        patience: Patience<'_>,
    ) -> Result<Vec<Atom>> {
        match self.read_single(reader, selection, self.atoms.TARGETS, patience) {
            Err(Error::TimedOut) => Err(Error::TimedOut),
            Err(err) => {
                log::trace!("Clipboard TARGETS query failed with {err:?}");
                Ok(Vec::new())
            }
            Ok(ClipboardData { bytes, format }) if format == self.atoms.ATOM => {
                Ok(Self::parse_formats(&bytes))
            }
            Ok(ClipboardData { format, .. }) => {
                log::trace!(
                    "Unexpected clipboard TARGETS format {}",
                    self.atom_name(format)
                );
                Ok(Vec::new())
            }
        }
    }

    fn parse_formats(bytes: &[u8]) -> Vec<Atom> {
        bytes
            .chunks_exact(4)
            .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect()
    }

    fn read_single(
        &self,
        reader: &XContext,
        selection: ClipboardKind,
        target_format: Atom,
        patience: Patience<'_>,
    ) -> Result<ClipboardData> {
        // Delete the property so that we can detect (using property notify)
        // when the selection owner receives our request.
        reader
            .conn
            .delete_property(reader.win_id, self.atoms.ARBOARD_CLIPBOARD)
            .map_err(into_unknown)?;

        // request to convert the clipboard selection to our data type(s)
        reader
            .conn
            .convert_selection(
                reader.win_id,
                self.atom_of(selection),
                target_format,
                self.atoms.ARBOARD_CLIPBOARD,
                Time::CURRENT_TIME,
            )
            .map_err(into_unknown)?;
        reader.conn.sync().map_err(into_unknown)?;

        log::trace!("Finished `convert_selection`");

        let mut incr_data: Vec<u8> = Vec::new();
        let mut using_incr = false;

        let mut timeout_end = patience.answer_by;

        while Instant::now() < timeout_end {
            if !(patience.wanted)() {
                return Err(Error::ContentNotAvailable);
            }
            let event = reader.conn.poll_for_event().map_err(into_unknown)?;
            let event = match event {
                Some(e) => e,
                None => {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
            };
            match event {
                // The first response after requesting a selection.
                Event::SelectionNotify(event) => {
                    log::trace!("Read SelectionNotify");
                    let result = self.handle_read_selection_notify(
                        reader,
                        target_format,
                        &mut using_incr,
                        &mut incr_data,
                        patience,
                        event,
                    )?;
                    match result {
                        ReadSelNotifyResult::GotData(data) => return Ok(data),
                        ReadSelNotifyResult::IncrStarted => {
                            // This means we received an indication that an the
                            // data is going to be sent INCRementally. Let's
                            // reset our timeout.
                            timeout_end = timeout_end.max(Instant::now() + patience.next_piece);
                        }
                        ReadSelNotifyResult::EventNotRecognized => (),
                    }
                }
                // If the previous SelectionNotify event specified that the data
                // will be sent in INCR segments, each segment is transferred in
                // a PropertyNotify event.
                Event::PropertyNotify(event) => {
                    let result = self.handle_read_property_notify(
                        reader,
                        target_format,
                        using_incr,
                        &mut incr_data,
                        &mut timeout_end,
                        patience,
                        event,
                    )?;
                    if result {
                        return Ok(ClipboardData {
                            bytes: incr_data,
                            format: target_format,
                        });
                    }
                }
                _ => log::trace!(
                    "An unexpected event arrived while reading the clipboard: {:?}",
                    event
                ),
            }
        }
        log::info!("Time-out hit while reading the clipboard.");
        Err(Error::TimedOut)
    }

    fn atom_of(&self, selection: ClipboardKind) -> Atom {
        match selection {
            ClipboardKind::Clipboard => self.atoms.CLIPBOARD,
            ClipboardKind::Primary => self.atoms.PRIMARY,
            ClipboardKind::Secondary => self.atoms.SECONDARY,
        }
    }

    fn selection_of(&self, selection: ClipboardKind) -> &Selection {
        match selection {
            ClipboardKind::Clipboard => &self.clipboard,
            ClipboardKind::Primary => &self.primary,
            ClipboardKind::Secondary => &self.secondary,
        }
    }

    fn kind_of(&self, atom: Atom) -> Option<ClipboardKind> {
        match atom {
            a if a == self.atoms.CLIPBOARD => Some(ClipboardKind::Clipboard),
            a if a == self.atoms.PRIMARY => Some(ClipboardKind::Primary),
            a if a == self.atoms.SECONDARY => Some(ClipboardKind::Secondary),
            _ => None,
        }
    }

    fn is_owner(&self, selection: ClipboardKind) -> Result<bool> {
        let current = self
            .server
            .conn
            .get_selection_owner(self.atom_of(selection))
            .map_err(into_unknown)?
            .reply()
            .map_err(into_unknown)?
            .owner;

        Ok(current == self.server.win_id)
    }

    fn query_atom_name(&self, atom: x11rb::protocol::xproto::Atom) -> Result<String> {
        String::from_utf8(
            self.server
                .conn
                .get_atom_name(atom)
                .map_err(into_unknown)?
                .reply()
                .map_err(into_unknown)?
                .name,
        )
        .map_err(into_unknown)
    }

    fn atom_name(&self, atom: x11rb::protocol::xproto::Atom) -> &'static str {
        ATOM_NAME_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            match cache.entry(atom) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    let s = self
                        .query_atom_name(atom)
                        .map(|s| Box::leak(s.into_boxed_str()) as &str)
                        .unwrap_or("FAILED-TO-GET-THE-ATOM-NAME");
                    entry.insert(s);
                    s
                }
            }
        })
    }

    fn handle_read_selection_notify(
        &self,
        reader: &XContext,
        target_format: u32,
        using_incr: &mut bool,
        incr_data: &mut Vec<u8>,
        patience: Patience<'_>,
        event: SelectionNotifyEvent,
    ) -> Result<ReadSelNotifyResult> {
        // The property being set to NONE means that the `convert_selection`
        // failed.

        // According to: https://tronche.com/gui/x/icccm/sec-2.html#s-2.4
        // the target must be set to the same as what we requested.
        if event.property == NONE || event.target != target_format {
            return Err(Error::ContentNotAvailable);
        }
        if self.kind_of(event.selection).is_none() {
            log::info!(
                "Received a SelectionNotify for a selection other than CLIPBOARD, PRIMARY or SECONDARY. This is unexpected."
            );
            return Ok(ReadSelNotifyResult::EventNotRecognized);
        }
        if *using_incr {
            log::warn!("Received a SelectionNotify while already expecting INCR segments.");
            return Ok(ReadSelNotifyResult::EventNotRecognized);
        }
        // Accept any property type. The property type will typically match the format type except
        // when it is `TARGETS` in which case it is `ATOM`. `ANY` is provided to handle the case
        // where the clipboard is not convertible to the requested format. In this case
        // `reply.type_` will have format information, but `bytes` will only be non-empty if `ANY`
        // is provided.
        let property_type = AtomEnum::ANY;
        // request the selection
        let mut reply = reader
            .conn
            .get_property(
                true,
                event.requestor,
                event.property,
                property_type,
                0,
                patience.property_units(),
            )
            .map_err(into_unknown)?
            .reply()
            .map_err(into_unknown)?;

        // we found something
        if reply.type_ == self.atoms.INCR {
            // Note that we call the get_property again because we are
            // indicating that we are ready to receive the data by deleting the
            // property, however deleting only works if the type matches the
            // property type. But the type didn't match in the previous call.
            reply = reader
                .conn
                .get_property(
                    true,
                    event.requestor,
                    event.property,
                    self.atoms.INCR,
                    0,
                    patience.property_units(),
                )
                .map_err(into_unknown)?
                .reply()
                .map_err(into_unknown)?;
            log::trace!("Receiving INCR segments");
            *using_incr = true;
            if reply.value_len == 4 {
                let min_data_len = reply
                    .value32()
                    .and_then(|mut vals| vals.next())
                    .unwrap_or(0) as usize;
                patience.check_size(min_data_len)?;
                incr_data.reserve(min_data_len);
            }
            Ok(ReadSelNotifyResult::IncrStarted)
        } else {
            patience.check_size(reply.value.len())?;
            Ok(ReadSelNotifyResult::GotData(ClipboardData {
                bytes: reply.value,
                format: reply.type_,
            }))
        }
    }

    /// Returns Ok(true) when the incr_data is ready
    fn handle_read_property_notify(
        &self,
        reader: &XContext,
        target_format: u32,
        using_incr: bool,
        incr_data: &mut Vec<u8>,
        timeout_end: &mut Instant,
        patience: Patience<'_>,
        event: PropertyNotifyEvent,
    ) -> Result<bool> {
        if event.atom != self.atoms.ARBOARD_CLIPBOARD || event.state != Property::NEW_VALUE {
            return Ok(false);
        }
        if !using_incr {
            // This must mean the selection owner received our request, and is
            // now preparing the data
            return Ok(false);
        }
        let reply = reader
            .conn
            .get_property(
                true,
                event.window,
                event.atom,
                if target_format == self.atoms.TARGETS {
                    self.atoms.ATOM
                } else {
                    target_format
                },
                0,
                patience.property_units(),
            )
            .map_err(into_unknown)?
            .reply()
            .map_err(into_unknown)?;

        // log::trace!("Received segment. value_len {}", reply.value_len,);
        if reply.value_len == 0 {
            // This indicates that all the data has been sent.
            return Ok(true);
        }
        patience.check_size(incr_data.len() + reply.value.len())?;
        incr_data.extend(reply.value);

        // Let's reset our timeout, since we received a valid chunk.
        *timeout_end = Instant::now() + patience.next_piece;

        // Not yet complete
        Ok(false)
    }

    /// Answers one request. True when the whole contents were written by it.
    fn handle_selection_request(
        &self,
        event: SelectionRequestEvent,
        transfers: &mut Transfers,
    ) -> Result<bool> {
        let selection = match self.kind_of(event.selection) {
            Some(kind) => kind,
            None => {
                log::warn!(
                    "Received a selection request to a selection other than the CLIPBOARD, PRIMARY or SECONDARY. This is unexpected."
                );
                return Ok(false);
            }
        };

        transfers.forget(event.requestor, event.property);
        let success;
        let mut in_pieces = false;
        // we are asked for a list of supported conversion targets
        if event.target == self.atoms.TARGETS {
            log::trace!(
                "Handling TARGETS, dst property is {}",
                self.atom_name(event.property)
            );
            let mut targets = Vec::with_capacity(10);
            targets.push(self.atoms.TARGETS);
            targets.push(self.atoms.SAVE_TARGETS);
            let data = self.selection_of(selection).data.read();
            if let Some(data_list) = &*data {
                for data in data_list {
                    targets.push(data.format);
                    if data.format == self.atoms.UTF8_STRING {
                        // When we are storing a UTF8 string,
                        // add all equivalent formats to the supported targets
                        targets.push(self.atoms.UTF8_MIME_0);
                        targets.push(self.atoms.UTF8_MIME_1);
                    }
                }
            }
            self.server
                .conn
                .change_property32(
                    PropMode::REPLACE,
                    event.requestor,
                    event.property,
                    // TODO: change to `AtomEnum::ATOM`
                    self.atoms.ATOM,
                    &targets,
                )
                .map_err(into_unknown)?;
            self.server.conn.flush().map_err(into_unknown)?;
            success = true;
        } else {
            log::trace!("Handling request for (probably) the clipboard contents.");
            let data = self.selection_of(selection).data.read();
            if let Some(data_list) = &*data {
                success = match data_list.iter().find(|d| d.format == event.target) {
                    Some(data) if data.bytes.len() > clipboard_pieces::piece(&self.server.conn) => {
                        let to = (event.requestor, event.property, event.target);
                        transfers
                            .start(&self.server.conn, self.atoms.INCR, to, &data.bytes)
                            .map_err(into_unknown)?;
                        in_pieces = true;
                        true
                    }
                    Some(data) => {
                        self.server
                            .conn
                            .change_property8(
                                PropMode::REPLACE,
                                event.requestor,
                                event.property,
                                event.target,
                                &data.bytes,
                            )
                            .map_err(into_unknown)?;
                        self.server.conn.flush().map_err(into_unknown)?;
                        true
                    }
                    None => false,
                };
            } else {
                // This must mean that we lost ownership of the data
                // since the other side requested the selection.
                // Let's respond with the property set to none.
                success = false;
            }
        }
        // on failure we notify the requester of it
        let property = if success {
            event.property
        } else {
            AtomEnum::NONE.into()
        };
        // tell the requestor that we finished sending data
        self.server
            .conn
            .send_event(
                false,
                event.requestor,
                EventMask::NO_EVENT,
                SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: event.sequence,
                    time: event.time,
                    requestor: event.requestor,
                    selection: event.selection,
                    target: event.target,
                    property,
                },
            )
            .map_err(into_unknown)?;

        self.server.conn.flush().map_err(into_unknown)?;
        Ok(success && !in_pieces)
    }

    fn ask_clipboard_manager_to_request_our_data(&self) -> Result<()> {
        if self.server.win_id == 0 {
            // This shouldn't really ever happen but let's just check.
            log::error!("The server's window id was 0. This is unexpected");
            return Ok(());
        }

        if !self.is_owner(ClipboardKind::Clipboard)? {
            // We are not owning the clipboard, nothing to do.
            return Ok(());
        }
        if self
            .selection_of(ClipboardKind::Clipboard)
            .data
            .read()
            .is_none()
        {
            // If we don't have any data, there's nothing to do.
            return Ok(());
        }

        // It's important that we lock the state before sending the request
        // because we don't want the request server thread to lock the state
        // after the request but before we can lock it here.
        let mut handover_state = self.handover_state.lock();

        log::trace!("Sending the data to the clipboard manager");
        self.server
            .conn
            .convert_selection(
                self.server.win_id,
                self.atoms.CLIPBOARD_MANAGER,
                self.atoms.SAVE_TARGETS,
                self.atoms.ARBOARD_CLIPBOARD,
                Time::CURRENT_TIME,
            )
            .map_err(into_unknown)?;
        self.server.conn.flush().map_err(into_unknown)?;

        *handover_state = ManagerHandoverState::InProgress;
        // A large picture goes in pieces, each a round trip: the manager gets
        // longer while it keeps asking.
        let longest = Instant::now() + LONGEST_HANDOVER;
        loop {
            let served = self.served.load(Ordering::Relaxed);
            // Note that we are using a parking_lot condvar here, which doesn't wake up
            // spuriously
            let result = self
                .handover_cv
                .wait_for(&mut handover_state, Duration::from_millis(100));

            if *handover_state == ManagerHandoverState::Finished {
                return Ok(());
            }
            if !result.timed_out() {
                return Err(Error::unknown(
                    "The handover was not finished and the condvar didn't time out, yet the condvar wait ended. This should be unreachable.",
                ));
            }
            if served == self.served.load(Ordering::Relaxed) || Instant::now() >= longest {
                log::warn!(
                    "Could not hand the clipboard contents over to the clipboard manager. The request timed out."
                );
                return Ok(());
            }
        }
    }
}

fn serve_requests(context: Arc<Inner>) -> Result<(), Box<dyn std::error::Error>> {
    fn handover_finished(clip: &Arc<Inner>, mut handover_state: MutexGuard<ManagerHandoverState>) {
        log::trace!("Finishing clipboard manager handover.");
        *handover_state = ManagerHandoverState::Finished;

        // Not sure if unlocking the mutex is necessary here but better safe than sorry.
        drop(handover_state);

        clip.handover_cv.notify_all();
    }

    log::trace!("Started serve requests thread.");

    let _guard = gpui_util::defer(|| {
        context.serve_stopped.store(true, Ordering::Relaxed);
    });

    let mut written = false;
    let mut notified = false;
    let mut transfers = Transfers::default();

    loop {
        match context.server.conn.wait_for_event().map_err(into_unknown)? {
            Event::DestroyNotify(_) => {
                // This window is being destroyed.
                log::trace!("Clipboard server window is being destroyed x_x");
                return Ok(());
            }
            Event::SelectionClear(event) => {
                // TODO: check if this works
                // Someone else has new content in the clipboard, so it is
                // notifying us that we should delete our data now.
                log::trace!("Somebody else owns the clipboard now");

                if let Some(selection) = context.kind_of(event.selection) {
                    let selection = context.selection_of(selection);
                    let mut data_guard = selection.data.write();
                    *data_guard = None;

                    // It is important that this mutex is locked at the time of calling
                    // `notify_all` to prevent notifications getting lost in case the sleeping
                    // thread has unlocked its `data_guard` and is just about to sleep.
                    // It is also important that the RwLock is kept write-locked for the same
                    // reason.
                    let _guard = selection.mutex.lock();
                    selection.data_changed.notify_all();
                }
            }
            Event::SelectionRequest(event) => {
                log::trace!(
                    "SelectionRequest - selection is: {}, target is {}",
                    context.atom_name(event.selection),
                    context.atom_name(event.target),
                );
                // Someone is requesting the clipboard content from us.
                context.served.fetch_add(1, Ordering::Relaxed);
                let whole = context
                    .handle_selection_request(event, &mut transfers)
                    .map_err(into_unknown)?;

                // if we are in the progress of saving to the clipboard manager
                // make sure we save that we have finished writing
                let handover_state = context.handover_state.lock();
                if *handover_state == ManagerHandoverState::InProgress {
                    // Only set written, when the actual contents were written,
                    // not just a response to what TARGETS we have.
                    if event.target != context.atoms.TARGETS && whole {
                        log::trace!("The contents were written to the clipboard manager.");
                        written = true;
                        // if we have written and notified, make sure to notify that we are done
                        if notified {
                            handover_finished(&context, handover_state);
                        }
                    }
                }
            }
            Event::PropertyNotify(event) if event.state == Property::DELETE => {
                context.served.fetch_add(1, Ordering::Relaxed);
                let sent = transfers
                    .taken(&context.server.conn, event.window, event.atom)
                    .map_err(into_unknown)?;
                let handover_state = context.handover_state.lock();
                if sent && *handover_state == ManagerHandoverState::InProgress {
                    written = true;
                    if notified {
                        handover_finished(&context, handover_state);
                    }
                }
            }
            Event::SelectionNotify(event) => {
                // We've requested the clipboard content and this is the answer.
                // Considering that this thread is not responsible for reading
                // clipboard contents, this must come from the clipboard manager
                // signaling that the data was handed over successfully.
                if event.selection != context.atoms.CLIPBOARD_MANAGER {
                    log::error!(
                        "Received a `SelectionNotify` from a selection other than the CLIPBOARD_MANAGER. This is unexpected in this thread."
                    );
                    continue;
                }
                let handover_state = context.handover_state.lock();
                if *handover_state == ManagerHandoverState::InProgress {
                    // Note that some clipboard managers send a selection notify
                    // before even sending a request for the actual contents.
                    // (That's why we use the "notified" & "written" flags)
                    log::trace!(
                        "The clipboard manager indicated that it's done requesting the contents from us."
                    );
                    notified = true;

                    // One would think that we could also finish if the property
                    // here is set 0, because that indicates failure. However
                    // this is not the case; for example on KDE plasma 5.18, we
                    // immediately get a SelectionNotify with property set to 0,
                    // but following that, we also get a valid SelectionRequest
                    // from the clipboard manager.
                    if written {
                        handover_finished(&context, handover_state);
                    }
                }
            }
            _event => {
                // May be useful for debugging but nothing else really.
                //log::trace!("Received unwanted event: {:?}", event);
            }
        }
    }
}

pub(crate) struct Clipboard {
    inner: Arc<Inner>,
}

impl Clipboard {
    /// Returns the process's clipboard, connecting it to `display` if it doesn't exist yet.
    pub(crate) fn new(display: &str) -> Result<Self> {
        let mut global_cb = CLIPBOARD.lock();
        if let Some(global_cb) = &*global_cb {
            return Ok(Self {
                inner: Arc::clone(&global_cb.inner),
            });
        }
        // At this point we know that the clipboard does not exist.
        let ctx = Arc::new(Inner::new(display)?);
        let join_handle = std::thread::Builder::new()
            .name("Clipboard".to_owned())
            .spawn({
                let ctx = Arc::clone(&ctx);
                move || {
                    if let Err(error) = serve_requests(ctx) {
                        log::error!("Worker thread errored with: {}", error);
                    }
                }
            })
            .unwrap();
        *global_cb = Some(GlobalClipboard {
            inner: Arc::clone(&ctx),
            server_handle: join_handle,
        });
        Ok(Self { inner: ctx })
    }

    pub(crate) fn set_text(
        &self,
        message: Cow<'_, str>,
        selection: ClipboardKind,
        wait: WaitConfig,
    ) -> Result<()> {
        let data = vec![ClipboardData {
            bytes: message.into_owned().into_bytes(),
            format: self.inner.atoms.UTF8_STRING,
        }];
        self.inner.write(data, selection, wait)
    }

    fn image_format_atom(&self, format: ImageFormat) -> Atom {
        match format {
            ImageFormat::Png => self.inner.atoms.PNG__MIME,
            ImageFormat::Jpeg => self.inner.atoms.JPEG_MIME,
            ImageFormat::Webp => self.inner.atoms.WEBP_MIME,
            ImageFormat::Gif => self.inner.atoms.GIF__MIME,
            ImageFormat::Svg => self.inner.atoms.SVG__MIME,
            ImageFormat::Bmp => self.inner.atoms.BMP__MIME,
            ImageFormat::Tiff => self.inner.atoms.TIFF_MIME,
            ImageFormat::Ico => self.inner.atoms.ICO__MIME,
            ImageFormat::Pnm => self.inner.atoms.PNM__MIME,
        }
    }

    /// The picture another program offers, by what it answered to the last
    /// [`Self::get_text`]: it is not asked, and not waited for, a second time.
    pub(crate) fn offered_picture(&self, selection: ClipboardKind) -> Option<OfferedPicture> {
        if self.is_owner(selection) {
            return None;
        }
        let offered = self.inner.selection_of(selection).offered.lock();
        let (target, format) = ImageFormat::iter()
            .map(|format| (self.image_format_atom(format), format))
            .find(|(atom, _)| offered.contains(atom))?;
        let display = self.inner.display.clone();
        Some(OfferedPicture {
            format,
            read: Box::new(move |wanted| {
                // A connection of its own: `Drop` counts the owners of `inner`.
                let x = Inner::new(&display)?;
                let patience = Patience::for_picture(wanted);
                let data = x.read_single(&x.server, selection, target, patience)?;
                anyhow::ensure!(data.format == target, "it came in another format");
                Ok(data.bytes)
            }),
        })
    }

    /// Offers the text of `item`, its picture, or both.
    pub(crate) fn set_item(
        &self,
        item: &ClipboardItem,
        selection: ClipboardKind,
        wait: WaitConfig,
    ) -> Result<()> {
        let picture = copied_picture(item);
        let text = item.text();
        let mut data = Vec::new();
        if picture.is_none() || text.is_some() {
            data.push(ClipboardData {
                bytes: text.unwrap_or_default().into_bytes(),
                format: self.inner.atoms.UTF8_STRING,
            });
        }
        if let Some(image) = picture {
            data.push(ClipboardData {
                bytes: image.bytes.clone(),
                format: self.image_format_atom(image.format),
            });
        }
        self.inner.write(data, selection, wait)
    }

    /// Copied files, or a text.
    pub(crate) fn get_any(&self, selection: ClipboardKind) -> Result<ClipboardItem> {
        // Files are copied, never only selected.
        let atoms = &self.inner.atoms;
        let files = [atoms.GNOME_FILES, atoms.MATE_FILES, atoms.KDE_FILES];
        let wanted: &[Atom] = match selection {
            ClipboardKind::Clipboard => &files,
            _ => &[],
        };
        self.get_first(wanted, selection)
    }

    fn get_first(&self, files: &[Atom], selection: ClipboardKind) -> Result<ClipboardItem> {
        let text_format_atoms: &[Atom] = &[
            self.inner.atoms.UTF8_STRING,
            self.inner.atoms.UTF8_MIME_0,
            self.inner.atoms.UTF8_MIME_1,
            self.inner.atoms.STRING,
            self.inner.atoms.TEXT,
            self.inner.atoms.TEXT_MIME_UNKNOWN,
        ];

        // files first, as they are more specific, and read will return the first
        // format that the contents can be converted to
        let mut format_atoms = files.to_vec();
        format_atoms.extend_from_slice(text_format_atoms);

        let result = self.inner.read(&format_atoms, selection)?;

        log::trace!(
            "read clipboard as format {:?}",
            self.inner.atom_name(result.format)
        );

        if files.contains(&result.format) {
            return match copied_files(&result.bytes) {
                Some(item) => Ok(item),
                None => self.get_first(&[], selection),
            };
        }

        let text = if result.format == self.inner.atoms.STRING {
            // ISO Latin-1
            // See: https://stackoverflow.com/questions/28169745/what-are-the-options-to-convert-iso-8859-1-latin-1-to-a-string-utf-8
            result.bytes.into_iter().map(|c| c as char).collect()
        } else {
            String::from_utf8(result.bytes).map_err(|_| Error::ConversionFailure)?
        };
        Ok(ClipboardItem::new_string(text))
    }

    pub fn is_owner(&self, selection: ClipboardKind) -> bool {
        self.inner.is_owner(selection).unwrap_or(false)
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // There are always at least 3 owners:
        // the global, the server thread, and one `Clipboard::inner`
        const MIN_OWNERS: usize = 3;

        // We start with locking the global guard to prevent race
        // conditions below.
        let mut global_cb = CLIPBOARD.lock();
        if Arc::strong_count(&self.inner) == MIN_OWNERS {
            // If the are the only owners of the clipboard are ourselves and
            // the global object, then we should destroy the global object,
            // and send the data to the clipboard manager.
            //
            // The handover waits for the clipboard manager, so it runs on its own thread rather
            // than blocking this one, which can be the UI thread switching display modes. A
            // clipboard created meanwhile is independent of this one.
            let Some(global_cb) = global_cb.take() else {
                return;
            };
            let inner = Arc::clone(&self.inner);
            match std::thread::Builder::new()
                .name("Clipboard handover".to_owned())
                .spawn(move || shut_down(inner, global_cb))
            {
                Ok(handover) => HANDOVERS.lock().push(handover),
                Err(error) => {
                    log::error!(
                        "Failed to hand the clipboard over to the clipboard manager: {error}"
                    )
                }
            }
        }
    }
}

/// Threads handing a dropped clipboard's data to the clipboard manager.
static HANDOVERS: Mutex<Vec<JoinHandle<()>>> = parking_lot::const_mutex(Vec::new());

/// Waits for dropped clipboards to finish handing their data to the clipboard manager.
///
/// Called before the process exits, which would otherwise lose data still being handed over.
pub(crate) fn wait_for_clipboard_handovers() {
    let handovers = std::mem::take(&mut *HANDOVERS.lock());
    for handover in handovers {
        if handover.join().is_err() {
            log::error!("The clipboard handover thread panicked.");
        }
    }
}

/// Hands the clipboard's data to the clipboard manager, then stops serving it.
fn shut_down(inner: Arc<Inner>, global_cb: GlobalClipboard) {
    if let Err(e) = inner.ask_clipboard_manager_to_request_our_data() {
        log::error!(
            "Could not hand the clipboard data over to the clipboard manager: {}",
            e
        );
    }
    if let Err(e) = inner.server.conn.destroy_window(inner.server.win_id) {
        log::error!("Failed to destroy the clipboard window. Error: {}", e);
        return;
    }
    if let Err(e) = inner.server.conn.flush() {
        log::error!("Failed to flush the clipboard window. Error: {}", e);
        return;
    }
    if let Err(e) = global_cb.server_handle.join() {
        // Let's try extracting the error message
        let message;
        if let Some(msg) = e.downcast_ref::<&'static str>() {
            message = Some((*msg).to_string());
        } else if let Some(msg) = e.downcast_ref::<String>() {
            message = Some(msg.clone());
        } else {
            message = None;
        }
        if let Some(message) = message {
            log::error!(
                "The clipboard server thread panicked. Panic message: '{}'",
                message,
            );
        } else {
            log::error!("The clipboard server thread panicked.");
        }
    }
}

fn into_unknown<E: std::fmt::Display>(error: E) -> Error {
    Error::Unknown {
        description: error.to_string(),
    }
}

/// Clipboard selection
///
/// Linux has a concept of clipboard "selections" which tend to be used in different contexts. This
/// enum provides a way to get/set to a specific clipboard
///
/// See <https://specifications.freedesktop.org/clipboards-spec/clipboards-0.1.txt> for a better
/// description of the different clipboards.
#[derive(Copy, Clone, Debug)]
pub enum ClipboardKind {
    /// Typically used selection for explicit cut/copy/paste actions (ie. windows/macos like
    /// clipboard behavior)
    Clipboard,

    /// Typically used for mouse selections and/or currently selected text. Accessible via middle
    /// mouse click.
    Primary,

    /// The secondary clipboard is rarely used but theoretically available on X11.
    Secondary,
}

/// Configuration on how long to wait for a new X11 copy event is emitted.
#[derive(Default)]
pub(crate) enum WaitConfig {
    /// Waits until the given [`Instant`] has reached.
    #[allow(
        unused,
        reason = "Right now we don't wait for clipboard contents to sync on app close, but we may in the future"
    )]
    Until(Instant),

    /// Waits forever until a new event is reached.
    #[allow(
        unused,
        reason = "Right now we don't wait for clipboard contents to sync on app close, but we may in the future"
    )]
    Forever,

    /// It shouldn't wait.
    #[default]
    None,
}

#[non_exhaustive]
pub enum Error {
    /// The clipboard contents were not available in the requested format.
    /// This could either be due to the clipboard being empty or the clipboard contents having
    /// an incompatible format to the requested one (eg when calling `get_image` on text)
    ContentNotAvailable,

    /// The program that owns the clipboard did not answer in time.
    TimedOut,

    /// The native clipboard is not accessible due to being held by an other party.
    ///
    /// This "other party" could be a different process or it could be within
    /// the same program. So for example you may get this error when trying
    /// to interact with the clipboard from multiple threads at once.
    ///
    /// Note that it's OK to have multiple `Clipboard` instances. The underlying
    /// implementation will make sure that the native clipboard is only
    /// opened for transferring data and then closed as soon as possible.
    ClipboardOccupied,

    /// The image or the text that was about the be transferred to/from the clipboard could not be
    /// converted to the appropriate format.
    ConversionFailure,

    /// Any error that doesn't fit the other error types.
    ///
    /// The `description` field is only meant to help the developer and should not be relied on as a
    /// means to identify an error case during runtime.
    Unknown { description: String },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
			Error::ContentNotAvailable => f.write_str("The clipboard contents were not available in the requested format or the clipboard is empty."),
			Error::TimedOut => f.write_str("The program that owns the clipboard did not answer in time."),
			Error::ClipboardOccupied => f.write_str("The native clipboard is not accessible due to being held by an other party."),
			Error::ConversionFailure => f.write_str("The image or the text that was about the be transferred to/from the clipboard could not be converted to the appropriate format."),
			Error::Unknown { description } => f.write_fmt(format_args!("Unknown error while interacting with the clipboard: {description}")),
		}
    }
}

impl std::error::Error for Error {}

impl std::fmt::Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use Error::*;
        macro_rules! kind_to_str {
			($( $e: pat ),*) => {
				match self {
					$(
						$e => stringify!($e),
					)*
				}
			}
		}
        let name = kind_to_str!(
            ContentNotAvailable,
            TimedOut,
            ClipboardOccupied,
            ConversionFailure,
            Unknown { .. }
        );
        f.write_fmt(format_args!("{name} - \"{self}\""))
    }
}

impl Error {
    pub(crate) fn unknown<M: Into<String>>(message: M) -> Self {
        Error::Unknown {
            description: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead as _, BufReader},
        process::{Child, Command, Stdio},
        sync::mpsc,
    };
    use x11rb::protocol::xproto::ChangeWindowAttributesAux;

    struct Xvfb(Child);

    impl Drop for Xvfb {
        fn drop(&mut self) {
            self.0.kill().ok();
            self.0.wait().ok();
        }
    }

    /// An X server without a screen, or `None` where Xvfb is not installed.
    fn xvfb() -> Option<(Xvfb, String)> {
        let mut server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "64x64x24"])
            .args(["-nolisten", "tcp"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let out = server.stdout.take().unwrap();
        let server = Xvfb(server);
        let mut number = String::new();
        BufReader::new(out).read_line(&mut number).unwrap();
        Some((server, format!(":{}", number.trim())))
    }

    /// A program that offers `offers` and hands each over in pieces, the next
    /// one `pause` after the last was taken. Returns the formats it was asked for.
    fn program(
        display: &str,
        offers: impl Fn(&Atoms) -> Vec<(Atom, Vec<&'static [u8]>)>,
        pause: Duration,
    ) -> mpsc::Receiver<Atom> {
        let own = XContext::new(display).unwrap();
        let atoms = Atoms::new(&own.conn).unwrap().reply().unwrap();
        let offers = offers(&atoms);
        own.conn
            .set_selection_owner(own.win_id, atoms.CLIPBOARD, Time::CURRENT_TIME)
            .unwrap();
        own.conn.sync().unwrap();
        let (asked, was_asked) = mpsc::channel();
        std::thread::spawn(move || {
            loop {
                let Ok(event) = own.conn.wait_for_event() else {
                    return;
                };
                let Event::SelectionRequest(event) = event else {
                    continue;
                };
                asked.send(event.target).ok();
                answer(&own.conn, &atoms, &offers, pause, event);
            }
        });
        was_asked
    }

    fn answer(
        conn: &RustConnection,
        atoms: &Atoms,
        offers: &[(Atom, Vec<&'static [u8]>)],
        pause: Duration,
        event: SelectionRequestEvent,
    ) {
        let (window, property) = (event.requestor, event.property);
        let pieces = offers.iter().find(|(atom, _)| *atom == event.target);
        if event.target == atoms.TARGETS {
            let targets: Vec<_> = offers.iter().map(|(atom, _)| *atom).collect();
            conn.change_property32(PropMode::REPLACE, window, property, atoms.ATOM, &targets)
                .unwrap();
        } else if pieces.is_some() {
            let events = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
            conn.change_window_attributes(window, &events).unwrap();
            conn.change_property32(PropMode::REPLACE, window, property, atoms.INCR, &[1])
                .unwrap();
        }
        let answer = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: event.sequence,
            time: event.time,
            requestor: window,
            selection: event.selection,
            target: event.target,
            property,
        };
        conn.send_event(false, window, EventMask::NO_EVENT, answer)
            .unwrap();
        conn.flush().unwrap();
        let Some((_, pieces)) = pieces else {
            return;
        };
        for piece in pieces.iter().copied().chain([b"".as_slice()]) {
            loop {
                match conn.wait_for_event().unwrap() {
                    Event::PropertyNotify(taken) if taken.state == Property::DELETE => break,
                    _ => {}
                }
            }
            std::thread::sleep(pause);
            conn.change_property8(PropMode::REPLACE, window, property, event.target, piece)
                .unwrap();
            conn.flush().unwrap();
        }
    }

    fn clipboard(display: &str) -> Clipboard {
        Clipboard {
            inner: Arc::new(Inner::new(display).unwrap()),
        }
    }

    #[test]
    fn text_goes_before_a_picture() {
        let Some((_server, display)) = xvfb() else {
            return;
        };
        let _asked = program(
            &display,
            |a| {
                vec![
                    (a.PNG__MIME, vec![b"a picture"]),
                    (a.UTF8_STRING, vec![b"a text"]),
                ]
            },
            Duration::ZERO,
        );
        let item = clipboard(&display).get_any(ClipboardKind::Clipboard);
        assert_eq!(item.unwrap().text().as_deref(), Some("a text"));
    }

    #[test]
    fn a_picture_is_waited_for_beside_the_ui_thread() {
        let Some((_server, display)) = xvfb() else {
            return;
        };
        let asked = program(
            &display,
            |a| vec![(a.PNG__MIME, vec![b"a slow ", b"picture"])],
            SHORT_TIMEOUT_DUR * 20,
        );
        let clipboard = clipboard(&display);
        assert!(clipboard.get_any(ClipboardKind::Clipboard).is_err());
        let picture = clipboard.offered_picture(ClipboardKind::Clipboard).unwrap();
        let targets = clipboard.inner.atoms.TARGETS;
        assert!(
            asked.try_iter().all(|atom| atom == targets),
            "nothing but the list of formats before the picture is read"
        );
        assert_eq!(picture.format, ImageFormat::Png);
        assert_eq!((picture.read)(&|| true).unwrap(), b"a slow picture");
    }

    /// A program that owns the clipboard and hangs.
    fn hanging_program(display: &str) -> XContext {
        let own = XContext::new(display).unwrap();
        let atoms = Atoms::new(&own.conn).unwrap().reply().unwrap();
        own.conn
            .set_selection_owner(own.win_id, atoms.CLIPBOARD, Time::CURRENT_TIME)
            .unwrap();
        own.conn.sync().unwrap();
        own
    }

    #[test]
    fn a_program_that_does_not_answer_is_asked_once() {
        let Some((_server, display)) = xvfb() else {
            return;
        };
        let own = hanging_program(&display);
        let clipboard = clipboard(&display);
        let started = Instant::now();
        let text = clipboard.get_any(ClipboardKind::Clipboard);
        assert!(matches!(text, Err(Error::TimedOut)));
        assert!(
            clipboard
                .offered_picture(ClipboardKind::Clipboard)
                .is_none()
        );
        assert!(started.elapsed() < LONG_TIMEOUT_DUR * 3 / 2);
        let mut asked = Vec::new();
        while let Some(event) = own.conn.poll_for_event().unwrap() {
            if let Event::SelectionRequest(event) = event {
                asked.push(event.target);
            }
        }
        assert_eq!(asked, [clipboard.inner.atoms.TARGETS]);
    }

    #[test]
    fn a_picture_nobody_waits_for_is_given_up() {
        let Some((_server, display)) = xvfb() else {
            return;
        };
        let _own = hanging_program(&display);
        let x = Inner::new(&display).unwrap();
        let started = Instant::now();
        let wanted = || started.elapsed() < SHORT_TIMEOUT_DUR;
        let patience = Patience::for_picture(&wanted);
        let png = x.atoms.PNG__MIME;
        let read = x.read_single(&x.server, ClipboardKind::Clipboard, png, patience);
        assert!(read.is_err());
        assert!(started.elapsed() < PICTURE_PATIENCE / 2);
    }

    #[test]
    fn a_picture_that_is_too_large_is_not_read() {
        let Some((_server, display)) = xvfb() else {
            return;
        };
        let _asked = program(
            &display,
            |a| vec![(a.PNG__MIME, vec![b"a slow ", b"picture"])],
            Duration::ZERO,
        );
        for (largest, fits) in [(14, true), (13, false)] {
            let patience = Patience {
                largest,
                ..Patience::for_picture(&|| true)
            };
            let x = Inner::new(&display).unwrap();
            let png = x.atoms.PNG__MIME;
            let read = x.read_single(&x.server, ClipboardKind::Clipboard, png, patience);
            assert_eq!(read.is_ok(), fits, "at most {largest} bytes");
        }
    }

    fn served(clipboard: &Clipboard) {
        let inner = Arc::clone(&clipboard.inner);
        std::thread::spawn(move || serve_requests(inner).ok());
    }

    /// What a paste in another program gets for a picture copied here.
    fn pasted(display: &str) -> Vec<u8> {
        let other = clipboard(display);
        assert!(other.get_any(ClipboardKind::Clipboard).is_err(), "no text");
        let offered = other.offered_picture(ClipboardKind::Clipboard).unwrap();
        assert_eq!(offered.format, ImageFormat::Png);
        (offered.read)(&|| true).unwrap()
    }

    fn copy_picture(clipboard: &Clipboard, bytes: Vec<u8>) {
        let image = gpui::Image::from_bytes(ImageFormat::Png, bytes);
        let item = ClipboardItem::new_image(&image);
        clipboard
            .set_item(&item, ClipboardKind::Clipboard, WaitConfig::None)
            .unwrap();
    }

    #[test]
    fn a_copied_picture_reaches_another_program() {
        let Some((_server, display)) = xvfb() else {
            return;
        };
        let own = clipboard(&display);
        served(&own);
        // The second is more than one request to an X server carries.
        for length in [9, 20 * 1024 * 1024 + 7] {
            let bytes: Vec<u8> = (0..length).map(|i| (i % 251) as u8).collect();
            copy_picture(&own, bytes.clone());
            assert!(pasted(&display) == bytes, "{length} bytes");
        }
    }

    #[test]
    fn a_program_that_leaves_in_the_middle_does_not_stop_the_clipboard() {
        let Some((_server, display)) = xvfb() else {
            return;
        };
        let own = clipboard(&display);
        served(&own);
        let large = vec![7u8; 3 * 1024 * 1024];
        copy_picture(&own, large.clone());
        {
            let leaver = XContext::new(&display).unwrap();
            let atoms = Atoms::new(&leaver.conn).unwrap().reply().unwrap();
            leaver
                .conn
                .convert_selection(
                    leaver.win_id,
                    atoms.CLIPBOARD,
                    atoms.PNG__MIME,
                    atoms.ARBOARD_CLIPBOARD,
                    Time::CURRENT_TIME,
                )
                .unwrap();
            leaver.conn.flush().unwrap();
            loop {
                if let Event::SelectionNotify(_) = leaver.conn.wait_for_event().unwrap() {
                    break;
                }
            }
            // It takes the announcement, then goes before the first piece is read.
            leaver
                .conn
                .delete_property(leaver.win_id, atoms.ARBOARD_CLIPBOARD)
                .unwrap();
            leaver.conn.sync().unwrap();
        }
        assert!(pasted(&display) == large);
    }

    /// Asks `own`'s server for `target` in `property` and waits for the answer.
    fn ask(own: &XContext, atoms: &Atoms, target: Atom, property: Atom) {
        own.conn
            .convert_selection(
                own.win_id,
                atoms.CLIPBOARD,
                target,
                property,
                Time::CURRENT_TIME,
            )
            .unwrap();
        own.conn.flush().unwrap();
        loop {
            if let Event::SelectionNotify(_) = own.conn.wait_for_event().unwrap() {
                break;
            }
        }
    }

    #[test]
    fn a_new_request_ends_the_transfer_before_it() {
        let Some((_server, display)) = xvfb() else {
            return;
        };
        let own = clipboard(&display);
        served(&own);
        copy_picture(&own, vec![7u8; 3 * 1024 * 1024]);
        let other = XContext::new(&display).unwrap();
        let atoms = Atoms::new(&other.conn).unwrap().reply().unwrap();
        let property = atoms.ARBOARD_CLIPBOARD;
        ask(&other, &atoms, atoms.PNG__MIME, property);
        ask(&other, &atoms, atoms.TARGETS, property);
        other.conn.delete_property(other.win_id, property).unwrap();
        // Answered after the deletion was seen.
        ask(&other, &atoms, atoms.TARGETS, atoms.SAVE_TARGETS);
        let left = other
            .conn
            .get_property(false, other.win_id, property, AtomEnum::ANY, 0, 1)
            .unwrap()
            .reply()
            .unwrap();
        assert_eq!(left.type_, 0, "nothing more of the picture was written");
    }

    /// A clipboard manager that takes the picture when asked, each piece after
    /// `pause`; what it got comes over the channel.
    fn manager(display: &str, pause: Duration) -> mpsc::Receiver<Vec<u8>> {
        let own = XContext::new(display).unwrap();
        let atoms = Atoms::new(&own.conn).unwrap().reply().unwrap();
        own.conn
            .set_selection_owner(own.win_id, atoms.CLIPBOARD_MANAGER, Time::CURRENT_TIME)
            .unwrap();
        own.conn.sync().unwrap();
        let (got, kept) = mpsc::channel();
        std::thread::spawn(move || {
            let asked = loop {
                if let Event::SelectionRequest(asked) = own.conn.wait_for_event().unwrap() {
                    break asked;
                }
            };
            let property = atoms.ARBOARD_CLIPBOARD;
            ask(&own, &atoms, atoms.PNG__MIME, property);
            own.conn.delete_property(own.win_id, property).unwrap();
            own.conn.flush().unwrap();
            let mut bytes = Vec::new();
            loop {
                match own.conn.wait_for_event().unwrap() {
                    Event::PropertyNotify(e)
                        if e.atom == property && e.state == Property::NEW_VALUE => {}
                    _ => continue,
                }
                std::thread::sleep(pause);
                let piece = own
                    .conn
                    .get_property(true, own.win_id, property, AtomEnum::ANY, 0, u32::MAX / 4)
                    .unwrap()
                    .reply()
                    .unwrap();
                if piece.value.is_empty() {
                    break;
                }
                bytes.extend(piece.value);
            }
            let done = SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: asked.sequence,
                time: asked.time,
                requestor: asked.requestor,
                selection: asked.selection,
                target: asked.target,
                property: asked.property,
            };
            own.conn
                .send_event(false, asked.requestor, EventMask::NO_EVENT, done)
                .unwrap();
            own.conn.flush().unwrap();
            got.send(bytes).ok();
        });
        kept
    }

    #[test]
    fn a_manager_that_takes_a_picture_slowly_gets_all_of_it() {
        let Some((_server, display)) = xvfb() else {
            return;
        };
        let own = clipboard(&display);
        served(&own);
        let large = vec![5u8; 6 * 1024 * 1024];
        copy_picture(&own, large.clone());
        let kept = manager(&display, Duration::from_millis(40));
        own.inner
            .ask_clipboard_manager_to_request_our_data()
            .unwrap();
        let got = kept.recv_timeout(Duration::from_millis(50)).unwrap();
        assert!(got == large, "the handover waited for the whole picture");
    }
}
