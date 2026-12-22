//! Cuts the picture's messages into packets for the direct route, with spare packets that let the
//! viewer rebuild lost ones without waiting for a second copy. The viewer's side is
//! `web/src/direct.ts`; the layouts and the arithmetic must stay the same in both.

use bytes::Bytes;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Part of a message: type, route number, sequence u32, message u32, index u16, count u16, bytes.
const DATA: u8 = 0x21;
/// Spare packet: type, route number, first sequence u32, message u32, first index u16, packets
/// covered u8, spare index u8, parts in the message u16, length of the last covered part u16, bytes.
const SPARE: u8 = 0x22;
/// Says what was sent last, so a lost last packet is noticed: type, route number, next sequence
/// u32, round trip in ms u16.
const BEAT: u8 = 0x23;

/// Bytes of a message in one packet. With the headers of the layers below it stays under the 1,150
/// bytes that fit through phone networks and tunnels.
const PART: usize = 1000;
/// Data packets one set of spares covers. With the spares it must stay under 256.
const BLOCK: usize = 100;
/// Packets kept for a viewer that asks for one again.
pub const KEPT: usize = 6000;

/// Multiplication in GF(256), polynomial 0x11d: `EXP[LOG[a] + LOG[b]]`.
const fn tables() -> ([u8; 512], [u8; 256]) {
    let mut exp = [0u8; 512];
    let mut log = [0u8; 256];
    let mut x = 1u16;
    let mut i = 0;
    while i < 255 {
        exp[i] = x as u8;
        exp[i + 255] = x as u8;
        log[x as usize] = i as u8;
        x <<= 1;
        if x & 0x100 != 0 {
            x ^= 0x11d;
        }
        i += 1;
    }
    (exp, log)
}
static TABLES: ([u8; 512], [u8; 256]) = tables();

/// What spare `j` multiplies packet `i` by: 1 / ((255 - j) xor i), a Cauchy matrix, so any spares
/// rebuild as many lost packets as there are spares.
fn factor(j: usize, i: usize) -> usize {
    255 - TABLES.1[(255 - j) ^ i] as usize
}

struct Sent {
    packet: Bytes,
    at: Instant,
}

/// One route's outgoing packets, numbered from zero.
pub struct Sender {
    route: u8,
    next: u32,
    message: u32,
    sent: VecDeque<Sent>,
}

impl Sender {
    pub fn new(route: u8) -> Self {
        Sender {
            route,
            next: 0,
            message: 0,
            sent: VecDeque::new(),
        }
    }

    pub fn route(&self) -> u8 {
        self.route
    }

    /// The packets of one message, for a connection that loses `loss` of them (0.01: 1 in 100).
    pub fn message(&mut self, data: &[u8], loss: f32, out: &mut VecDeque<Bytes>) {
        let count = data.len().div_ceil(PART).max(1);
        let parts: Vec<&[u8]> = data.chunks(PART).collect();
        for (n, block) in parts.chunks(BLOCK).enumerate() {
            let first = self.next;
            for (i, part) in block.iter().enumerate() {
                let mut p = Vec::with_capacity(14 + part.len());
                p.extend([DATA, self.route]);
                p.extend(self.next.to_be_bytes());
                p.extend(self.message.to_be_bytes());
                p.extend(((n * BLOCK + i) as u16).to_be_bytes());
                p.extend((count as u16).to_be_bytes());
                p.extend_from_slice(part);
                let packet = Bytes::from(p);
                self.sent.push_back(Sent {
                    packet: packet.clone(),
                    at: Instant::now(),
                });
                if self.sent.len() > KEPT {
                    self.sent.pop_front();
                }
                out.push_back(packet);
                self.next = self.next.wrapping_add(1);
            }
            for j in 0..spares(block.len(), loss) {
                let mut p = Vec::with_capacity(18 + block[0].len());
                p.extend([SPARE, self.route]);
                p.extend(first.to_be_bytes());
                p.extend(self.message.to_be_bytes());
                p.extend(((n * BLOCK) as u16).to_be_bytes());
                p.extend([block.len() as u8, j as u8]);
                p.extend((count as u16).to_be_bytes());
                p.extend((block[block.len() - 1].len() as u16).to_be_bytes());
                let head = p.len();
                p.resize(head + block[0].len(), 0);
                for (i, part) in block.iter().enumerate() {
                    let f = factor(j, i);
                    for (o, &b) in p[head..].iter_mut().zip(part.iter()) {
                        if b != 0 {
                            *o ^= TABLES.0[f + TABLES.1[b as usize] as usize];
                        }
                    }
                }
                out.push_back(Bytes::from(p));
            }
        }
        self.message = self.message.wrapping_add(1);
    }

    /// The packet with this number once more, unless it was sent less than `wait` ago.
    pub fn again(&mut self, sequence: u32, wait: Duration) -> Option<Bytes> {
        let back = self.next.wrapping_sub(sequence) as usize;
        let sent = self
            .sent
            .len()
            .checked_sub(back)
            .and_then(|i| self.sent.get_mut(i))?;
        if sent.at.elapsed() < wait {
            return None;
        }
        sent.at = Instant::now();
        Some(sent.packet.clone())
    }

    pub fn beat(&self, rtt_ms: u32) -> Vec<u8> {
        let mut p = vec![BEAT, self.route];
        p.extend(self.next.to_be_bytes());
        p.extend((rtt_ms.min(u16::MAX as u32) as u16).to_be_bytes());
        p
    }
}

/// Spares for `n` packets: what is lost on average plus two and a half times the usual spread, so
/// about 1 set in 100 needs a second copy.
fn spares(n: usize, loss: f32) -> usize {
    if loss < 0.001 {
        return 0;
    }
    let lost = n as f32 * loss;
    ((lost + 2.5 * lost.sqrt()).ceil() as usize).clamp(1, n.min(100))
}
