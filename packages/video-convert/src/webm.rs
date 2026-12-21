//! A small WebM writer: one VP9 video track and one Opus sound track, clusters starting at each
//! keyframe, and cues so the player can seek. The whole file is built in memory: a converted video
//! is at most a couple of minutes, small enough to embed in a page.

/// One coded frame of a track, with its time in milliseconds.
pub(crate) struct Block {
    pub(crate) track: u64,
    pub(crate) time_ms: i64,
    pub(crate) keyframe: bool,
    pub(crate) data: Vec<u8>,
}

pub(crate) struct VideoTrack {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

pub(crate) struct AudioTrack {
    pub(crate) channels: u32,
    pub(crate) head: Vec<u8>,
    pub(crate) pre_skip: u16,
}

pub(crate) const VIDEO_TRACK: u64 = 1;
pub(crate) const AUDIO_TRACK: u64 = 2;

/// A cluster's blocks keep their time as a 16-bit offset from the cluster's; a new cluster starts
/// well before that runs out.
const CLUSTER_MAX_MS: i64 = 5_000;

pub(crate) fn write(
    video: Option<&VideoTrack>,
    audio: Option<&AudioTrack>,
    mut blocks: Vec<Block>,
    duration_ms: f64,
) -> Vec<u8> {
    blocks.sort_by_key(|block| (block.time_ms, block.track));
    let mut out = Vec::new();
    element(
        &mut out,
        0x1A45DFA3,
        &concat(&[
            uint(0x4286, 1),
            uint(0x42F7, 1),
            uint(0x42F2, 4),
            uint(0x42F3, 8),
            string(0x4282, "webm"),
            uint(0x4287, 4),
            uint(0x4285, 2),
        ]),
    );

    let info = {
        let mut body = uint(0x2AD7B1, 1_000_000);
        body.extend(string(0x4D80, "Ghostex"));
        body.extend(string(0x5741, "Ghostex"));
        body.extend(float(0x4489, duration_ms.max(0.0)));
        wrap(0x1549A966, &body)
    };
    let mut entries = Vec::new();
    if let Some(video) = video {
        let mut body = uint(0xD7, VIDEO_TRACK);
        body.extend(uint(0x73C5, VIDEO_TRACK));
        body.extend(uint(0x83, 1));
        body.extend(uint(0x9C, 0));
        body.extend(string(0x86, "V_VP9"));
        body.extend(wrap(
            0xE0,
            &concat(&[
                uint(0xB0, video.width as u64),
                uint(0xBA, video.height as u64),
            ]),
        ));
        entries.extend(wrap(0xAE, &body));
    }
    if let Some(audio) = audio {
        let mut body = uint(0xD7, AUDIO_TRACK);
        body.extend(uint(0x73C5, AUDIO_TRACK));
        body.extend(uint(0x83, 2));
        body.extend(uint(0x9C, 0));
        body.extend(string(0x86, "A_OPUS"));
        body.extend(binary(0x63A2, &audio.head));
        // Nanoseconds: the samples the decoder skips, and how far back it must start after a seek.
        body.extend(uint(0x56AA, audio.pre_skip as u64 * 1_000_000_000 / 48_000));
        body.extend(uint(0x56BB, 80_000_000));
        body.extend(wrap(
            0xE1,
            &concat(&[float(0xB5, 48_000.0), uint(0x9F, audio.channels as u64)]),
        ));
        entries.extend(wrap(0xAE, &body));
    }
    let tracks = wrap(0x1654AE6B, &entries);

    // The seek head names where the cues are, which is known only once the clusters are laid out,
    // so its position field has a fixed 8-byte size.
    let seek_head_len = wrap(
        0x114D9B74,
        &wrap(
            0x4DBB,
            &concat(&[binary(0x53AB, &id_bytes(0x1C53BB6B)), uint_fixed(0x53AC, 0)]),
        ),
    )
    .len();
    let clusters_start = seek_head_len + info.len() + tracks.len();
    let mut clusters = Vec::new();
    let mut cues = Vec::new();
    let mut index = 0;
    while index < blocks.len() {
        let cluster_time = blocks[index].time_ms.max(0);
        let position = clusters_start + clusters.len();
        let mut body = uint(0xE7, cluster_time as u64);
        let mut first = true;
        while index < blocks.len() {
            let block = &blocks[index];
            let offset = block.time_ms - cluster_time;
            let starts_new = block.track == VIDEO_TRACK && block.keyframe && !first;
            if !first && (starts_new || offset >= CLUSTER_MAX_MS || offset < 0) {
                break;
            }
            if block.track == VIDEO_TRACK && block.keyframe {
                cues.extend(wrap(
                    0xBB,
                    &concat(&[
                        uint(0xB3, block.time_ms.max(0) as u64),
                        wrap(
                            0xB7,
                            &concat(&[uint(0xF7, VIDEO_TRACK), uint(0xF1, position as u64)]),
                        ),
                    ]),
                ));
            }
            let mut simple = vec![0x80 | block.track as u8];
            simple.extend_from_slice(
                &(offset.clamp(i16::MIN as i64, i16::MAX as i64) as i16).to_be_bytes(),
            );
            let keyframe = block.track == AUDIO_TRACK || block.keyframe;
            simple.push(if keyframe { 0x80 } else { 0x00 });
            simple.extend_from_slice(&block.data);
            body.extend(binary(0xA3, &simple));
            first = false;
            index += 1;
        }
        clusters.extend(wrap(0x1F43B675, &body));
    }
    let cues_position = clusters_start + clusters.len();
    let seek_head = wrap(
        0x114D9B74,
        &wrap(
            0x4DBB,
            &concat(&[
                binary(0x53AB, &id_bytes(0x1C53BB6B)),
                uint_fixed(0x53AC, cues_position as u64),
            ]),
        ),
    );
    let mut segment = seek_head;
    segment.extend(info);
    segment.extend(tracks);
    segment.extend(clusters);
    if !cues.is_empty() {
        segment.extend(wrap(0x1C53BB6B, &cues));
    }
    element(&mut out, 0x18538067, &segment);
    out
}

fn concat(parts: &[Vec<u8>]) -> Vec<u8> {
    parts.concat()
}

fn id_bytes(id: u32) -> Vec<u8> {
    let bytes = id.to_be_bytes();
    let skip = bytes.iter().take_while(|byte| **byte == 0).count();
    bytes[skip..].to_vec()
}

/// An element's size as an EBML variable-length number, in the fewest bytes.
fn size_bytes(size: u64) -> Vec<u8> {
    for length in 1..=8u32 {
        // All ones is reserved for "unknown size".
        if size < (1u64 << (7 * length)) - 1 {
            let marked = size | (1u64 << (7 * length));
            return marked.to_be_bytes()[(8 - length as usize)..].to_vec();
        }
    }
    let mut bytes = vec![0x01];
    bytes.extend_from_slice(&size.to_be_bytes()[1..]);
    bytes
}

fn element(out: &mut Vec<u8>, id: u32, body: &[u8]) {
    out.extend(id_bytes(id));
    out.extend(size_bytes(body.len() as u64));
    out.extend_from_slice(body);
}

fn wrap(id: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 12);
    element(&mut out, id, body);
    out
}

fn uint(id: u32, value: u64) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let skip = bytes.iter().take_while(|byte| **byte == 0).count().min(7);
    wrap(id, &bytes[skip..])
}

fn uint_fixed(id: u32, value: u64) -> Vec<u8> {
    wrap(id, &value.to_be_bytes())
}

fn float(id: u32, value: f64) -> Vec<u8> {
    wrap(id, &value.to_be_bytes())
}

fn string(id: u32, value: &str) -> Vec<u8> {
    wrap(id, value.as_bytes())
}

fn binary(id: u32, value: &[u8]) -> Vec<u8> {
    wrap(id, value)
}
