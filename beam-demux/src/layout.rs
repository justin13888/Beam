//! Where a file says its parts are, read ahead of the parser.
//!
//! The parser keeps two things to itself that playing over a network needs:
//! which keyframes the file's index lists, without which a seek has to read
//! seconds of film to find one, and whether the file is as long as it says.

use crate::reader::ByteSourceReader;
use std::collections::HashSet;
use std::io::{Error, Read, Result, Seek, SeekFrom};

const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const SEEK_POSITION: u32 = 0x53AC;
const CLUSTER: u32 = 0x1F43_B675;
const CUES: u32 = 0x1C53_BB6B;
const CUE_POINT: u32 = 0xBB;
const CUE_TIME: u32 = 0xB3;
const CUE_TRACK_POSITIONS: u32 = 0xB7;
const CUE_TRACK: u32 = 0xF7;

/// One entry of a file's index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cue {
    pub(crate) track: u64,
    /// In the file's own timestamp ticks.
    pub(crate) ticks: u64,
}

/// What a file says about its own layout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Layout {
    /// The file is shorter than its Segment says. A copy that stopped part-way
    /// may end between two blocks, which reads as the end of the film.
    pub(crate) is_cut_short: bool,
    /// The index, in order of time.
    cues: Vec<Cue>,
}

impl Layout {
    /// Read the layout, leaving `reader` at the start.
    ///
    /// Total: what cannot be read is left out, because refusing a damaged file
    /// is the parser's to do, and a file without an index is only slower.
    pub(crate) fn read(reader: &mut ByteSourceReader) -> Self {
        let mut layout = Self::default();
        let _ = layout.fill(reader);
        layout.cues.sort_by_key(|cue| cue.ticks);
        // Nothing is before the start, so this cannot fail.
        let _ = reader.seek(SeekFrom::Start(0));
        layout
    }

    /// The last entry for one of `tracks` at or before `ticks`.
    pub(crate) fn cue_before(&self, ticks: u64, tracks: &HashSet<u64>) -> Option<Cue> {
        let end = self.cues.partition_point(|cue| cue.ticks <= ticks);
        self.cues[..end]
            .iter()
            .rev()
            .find(|cue| tracks.contains(&cue.track))
            .copied()
    }

    fn fill(&mut self, reader: &mut ByteSourceReader) -> Result<()> {
        // The EBML header, whose children do not matter here.
        let header = Element::read(reader)?;
        header.skip(reader)?;
        let segment = Element::read(reader)?;
        if segment.id != SEGMENT {
            return Ok(());
        }
        self.is_cut_short = segment.end.is_some_and(|end| end > reader.len());

        let mut cues_at = None;
        loop {
            let element = Element::read(reader)?;
            match element.id {
                SEEK_HEAD => {
                    if let Some(position) = position_of_cues(reader, element)? {
                        cues_at = Some(segment.start.saturating_add(position));
                    }
                }
                CUES => return self.read_cues(reader, element),
                // The index is on one side of the clusters or the other, and
                // reading past them to look would be reading the whole file.
                CLUSTER => break,
                _ => {}
            }
            element.skip(reader)?;
        }
        let Some(position) = cues_at else {
            return Ok(());
        };
        reader.seek(SeekFrom::Start(position))?;
        let cues = Element::read(reader)?;
        if cues.id == CUES {
            self.read_cues(reader, cues)?;
        }
        Ok(())
    }

    fn read_cues(&mut self, reader: &mut ByteSourceReader, cues: Element) -> Result<()> {
        while let Some(point) = cues.next_child(reader)? {
            if point.id == CUE_POINT {
                self.read_cue_point(reader, point)?;
            }
            point.skip(reader)?;
        }
        Ok(())
    }

    fn read_cue_point(&mut self, reader: &mut ByteSourceReader, point: Element) -> Result<()> {
        let mut ticks = None;
        let mut tracks = Vec::new();
        while let Some(field) = point.next_child(reader)? {
            match field.id {
                CUE_TIME => ticks = Some(field.read_number(reader)?),
                CUE_TRACK_POSITIONS => {
                    while let Some(position) = field.next_child(reader)? {
                        if position.id == CUE_TRACK {
                            tracks.push(position.read_number(reader)?);
                        }
                        position.skip(reader)?;
                    }
                }
                _ => {}
            }
            field.skip(reader)?;
        }
        if let Some(ticks) = ticks {
            self.cues
                .extend(tracks.into_iter().map(|track| Cue { track, ticks }));
        }
        Ok(())
    }
}

/// Where a `SeekHead` says the index is, from the start of the Segment's data.
fn position_of_cues(reader: &mut ByteSourceReader, seek_head: Element) -> Result<Option<u64>> {
    let mut found = None;
    while let Some(entry) = seek_head.next_child(reader)? {
        let (mut id, mut position) = (None, None);
        if entry.id == SEEK {
            while let Some(field) = entry.next_child(reader)? {
                match field.id {
                    SEEK_ID => id = Some(field.read_number(reader)?),
                    SEEK_POSITION => position = Some(field.read_number(reader)?),
                    _ => {}
                }
                field.skip(reader)?;
            }
        }
        if id == Some(u64::from(CUES)) {
            found = position;
        }
        entry.skip(reader)?;
    }
    Ok(found)
}

/// An element's header.
#[derive(Debug, Clone, Copy)]
struct Element {
    id: u32,
    /// Where its content starts.
    start: u64,
    /// Where its content ends, unless it was written before anyone knew.
    end: Option<u64>,
}

impl Element {
    /// Read the header at the reader's position, leaving it at the content.
    fn read(reader: &mut ByteSourceReader) -> Result<Self> {
        let (id, _) = read_variable(reader)?;
        let id = u32::try_from(id).map_err(|_| Error::other("an element ID too long"))?;
        let (size, size_length) = read_variable(reader)?;
        // The length marker is part of an ID but not of a size.
        let unknown = (1_u64 << (7 * size_length)) - 1;
        let size = size & unknown;
        let start = reader.stream_position()?;
        Ok(Self {
            id,
            start,
            end: (size != unknown).then(|| start.saturating_add(size)),
        })
    }

    /// The next element inside this one, from the reader's position.
    fn next_child(self, reader: &mut ByteSourceReader) -> Result<Option<Self>> {
        let is_inside = self.end.is_some_and(|end| reader.position() < end);
        is_inside.then(|| Self::read(reader)).transpose()
    }

    /// Go to what follows this element.
    fn skip(self, reader: &mut ByteSourceReader) -> Result<()> {
        let end = self
            .end
            .ok_or_else(|| Error::other("an element of unknown size"))?;
        reader.seek(SeekFrom::Start(end)).map(drop)
    }

    /// This element's content as an unsigned number.
    fn read_number(self, reader: &mut ByteSourceReader) -> Result<u64> {
        let length = self.end.map_or(u64::MAX, |end| end - self.start);
        let mut bytes = [0; 8];
        let bytes = usize::try_from(length)
            .ok()
            .and_then(|length| bytes.get_mut(..length))
            .ok_or_else(|| Error::other("a number longer than eight bytes"))?;
        reader.read_exact(bytes)?;
        Ok(bytes
            .iter()
            .fold(0, |value, &byte| value << 8 | u64::from(byte)))
    }
}

/// A variable-length integer with its marker bit, and how many bytes it took.
fn read_variable(reader: &mut ByteSourceReader) -> Result<(u64, u32)> {
    let mut first = [0; 1];
    reader.read_exact(&mut first)?;
    // The count of leading zeros says how many bytes follow.
    let following = first[0].leading_zeros();
    let mut rest = [0; 7];
    let rest = rest
        .get_mut(..following as usize)
        .ok_or_else(|| Error::other("an integer longer than eight bytes"))?;
    reader.read_exact(rest)?;
    let value = rest.iter().fold(u64::from(first[0]), |value, &byte| {
        value << 8 | u64::from(byte)
    });
    Ok((value, following + 1))
}
