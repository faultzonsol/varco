/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the system's fonts in a page's process, which can open no file. It asks the
//! app's process, that of the font service, for the files and for the font of a character.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, OnceLock, Weak};

use parking_lot::Mutex;
use servo_base::generic_channel::{self, GenericSender, GenericSharedMemory};

use crate::{
    FontData, FontDataAndIndex, FontTemplate, LocalFontIdentifier, SystemFontServiceMessage,
    SystemFontServiceProxySender,
};

static SERVICE: OnceLock<Mutex<GenericSender<SystemFontServiceMessage>>> = OnceLock::new();

/// From here on this process asks for its fonts. Before the first page.
pub fn ask_for_fonts(service: &SystemFontServiceProxySender) {
    let _ = SERVICE.set(Mutex::new(service.0.clone()));
}

/// Whether this is a page's process.
pub fn asks_for_fonts() -> bool {
    SERVICE.get().is_some()
}

/// The file of a font of the system. In the process it is there once, as long as it is in use.
pub(crate) fn file(font: &LocalFontIdentifier) -> Option<FontDataAndIndex> {
    type Files = HashMap<LocalFontIdentifier, (Weak<GenericSharedMemory>, u32)>;
    static FILES: LazyLock<Mutex<Files>> = LazyLock::new(Default::default);

    let mut files = FILES.lock();
    if let Some((data, index)) = files.get(font) &&
        let Some(data) = data.upgrade()
    {
        return Some(FontDataAndIndex {
            data: FontData::SharedMemory(data),
            index: *index,
        });
    }
    let (sender, receiver) = generic_channel::channel()?;
    SERVICE
        .get()?
        .lock()
        .send(SystemFontServiceMessage::GetFontFile(font.clone(), sender))
        .ok()?;
    let file: FontDataAndIndex = receiver.recv().ok()??;
    if let FontData::SharedMemory(data) = &file.data {
        files.retain(|_, (data, _)| data.strong_count() > 0);
        files.insert(font.clone(), (Arc::downgrade(data), file.index));
    }
    Some(file)
}

/// Whichever font of the system has this character.
pub fn font_for_character(
    character: char,
    language: &str,
    bold: bool,
    slanted: bool,
) -> Option<FontTemplate> {
    let (sender, receiver) = generic_channel::channel()?;
    SERVICE
        .get()?
        .lock()
        .send(SystemFontServiceMessage::GetFontForCharacter(
            character,
            language.to_owned(),
            bold,
            slanted,
            sender,
        ))
        .ok()?;
    receiver.recv().ok()?
}
