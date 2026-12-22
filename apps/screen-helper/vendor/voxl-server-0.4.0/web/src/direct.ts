// Ghostex: the viewer's end of the direct route (src/direct/mod.rs): puts the picture's messages
// back together from packets that may arrive in any order or not at all. Lost packets are rebuilt
// from the spares sent with them, or asked for again. The packet layouts and the arithmetic must
// stay the same as in src/direct/repair.rs.

const DATA = 0x21;
const SPARE = 0x22;
const BEAT = 0x23;

/** How long a gap may be filled by a spare still on its way: a big picture takes this long to
 * leave. */
const SPARE_MS = 20;
/** The same once something later than the picture and its spares is here: mere reordering. */
const REORDER_MS = 4;
/** Packets kept for a route the WebSocket has not announced yet. */
const MAX_EARLY = 6000;

const EXP = new Uint8Array(512);
const LOG = new Uint8Array(256);
for (let i = 0, x = 1; i < 255; i++) {
	EXP[i] = EXP[i + 255] = x;
	LOG[x] = i;
	x <<= 1;
	if (x & 0x100) x ^= 0x11d;
}
const mul = (a: number, b: number) => (a && b ? EXP[LOG[a] + LOG[b]] : 0);
const inverse = (a: number) => EXP[255 - LOG[a]];
/** What spare `j` multiplies packet `i` by. */
const factor = (j: number, i: number) => inverse((255 - j) ^ i);

/** `to` xor= `by` * `from`. */
function addScaled(to: Uint8Array, from: Uint8Array, by: number) {
	if (!by) return;
	const l = LOG[by];
	for (let i = 0; i < from.length; i++)
		if (from[i]) to[i] ^= EXP[LOG[from[i]] + l];
}

interface Spares {
	/** Sequence number of the first packet covered. */
	first: number;
	covered: number;
	/** Bytes in the last packet covered; the others are as long as the spares. */
	last: number;
	rows: Map<number, Uint8Array>;
}
interface Message {
	parts: (Uint8Array | undefined)[];
	got: number;
	/** Arrival of the last packet that did not have to be asked for again. */
	at: number;
	/** By the index of the first packet they cover. */
	spares: Map<number, Spares>;
}
interface Gap {
	at: number;
	/** When to ask for it (again). */
	due: number;
	tries: number;
}

export interface DirectOut {
	/** One message, in order; `held`: ms it waited for repairs. */
	deliver(message: Uint8Array, held: number): void;
	/** Sends a line back on the route. */
	reply(line: string): void;
	/** The picture is on this route from here on, and starts with a whole one. */
	started(): void;
	/** Something could not be repaired: the picture must start over. */
	lost(): void;
}

export class Direct {
	on = false;
	/** The last ack, sent again whenever the server checks in: a lost one would stop the picture. */
	private acked = 'b';
	private route = 0;
	private early: ArrayBuffer[] = [];
	private messages = new Map<number, Message>();
	private gaps = new Map<number, Gap>();
	/** The next message to deliver, the highest seen, and the next packet number expected. */
	private next = 0;
	private highest = -1;
	private top = 0;
	private rtt = 50;
	private timer: ReturnType<typeof setInterval> | null = null;
	private lostCount = 0;
	private total = 0;
	private reported = 0;

	constructor(private out: DirectOut) {}

	/** The WebSocket carries the picture again. `number` is later than that of any route so far, so
	 * packets still on their way from one don't bring it back. */
	stop(number: number) {
		this.restart(number, false);
	}

	/** This route carries the picture from here on. */
	use(route: number) {
		if (!this.on || route !== this.route) this.restart(route, true);
	}

	private restart(route: number, on: boolean) {
		this.acked = 'b';
		this.on = on;
		this.route = route;
		this.messages.clear();
		this.gaps.clear();
		this.next = 0;
		this.highest = -1;
		this.top = 0;
		if (this.timer) clearInterval(this.timer);
		this.timer = null;
		if (!on) return;
		this.timer = setInterval(() => this.tick(), 5);
		const early = this.early;
		this.early = [];
		for (const p of early) this.packet(p);
	}

	ack(line: string) {
		this.acked = line;
		this.out.reply(line);
	}

	packet(buf: ArrayBuffer) {
		const v = new DataView(buf);
		if (v.byteLength < 6) return;
		const kind = v.getUint8(0);
		if (kind === BEAT) this.out.reply(this.acked);
		const ahead = (v.getUint8(1) - this.route) & 0xff;
		if (!this.on && kind !== BEAT && ahead > 0 && ahead < 128) {
			// The WebSocket says so too, but behind the pictures it is still carrying.
			this.use(v.getUint8(1));
			this.out.started();
		} else if (!this.on || ahead) {
			// A later route starts once the WebSocket has brought the new screen size.
			if (this.on && ahead < 128 && this.early.length < MAX_EARLY)
				this.early.push(buf);
			return;
		}
		const now = performance.now();
		if (kind === DATA && v.byteLength >= 14) this.data(v, now);
		else if (kind === SPARE && v.byteLength >= 18) this.spare(v, now);
		else if (kind === BEAT && v.byteLength >= 8) {
			this.expect(v.getUint32(2), now);
			this.hurry(this.top, now);
			this.rtt = v.getUint16(6) || 50;
		}
		this.pump(now);
	}

	/** Everything below `top` was sent: what is not here is missing. */
	private expect(top: number, now: number) {
		for (; this.top < top; this.top++) {
			this.gaps.set(this.top, { at: now, due: now + SPARE_MS, tries: 0 });
			this.total++;
		}
	}

	/** Everything sent for the packets before `sequence` is here or lost. */
	private hurry(sequence: number, now: number) {
		for (const [s, gap] of this.gaps)
			if (s < sequence && !gap.tries)
				gap.due = Math.min(gap.due, now + REORDER_MS);
	}

	private message(id: number, count: number, now: number): Message {
		let m = this.messages.get(id);
		if (!m) {
			m = { parts: new Array(count), got: 0, at: now, spares: new Map() };
			this.messages.set(id, m);
			this.highest = Math.max(this.highest, id);
		}
		return m;
	}

	private data(v: DataView, now: number) {
		const sequence = v.getUint32(2);
		const id = v.getUint32(6);
		const index = v.getUint16(10);
		this.expect(sequence + 1, now);
		const gap = this.gaps.get(sequence);
		if (!gap) return; // A second copy.
		this.gaps.delete(sequence);
		if (!index) this.hurry(sequence, now);
		if (id < this.next) return;
		const m = this.message(id, v.getUint16(12), now);
		if (m.parts[index]) return;
		m.parts[index] = new Uint8Array(v.buffer, 14);
		m.got++;
		if (!gap.tries) m.at = now;
		if (m.got < m.parts.length)
			for (const [base, s] of m.spares)
				if (index >= base && index < base + s.covered) this.rebuild(m, base, s);
	}

	private spare(v: DataView, now: number) {
		const first = v.getUint32(2);
		const id = v.getUint32(6);
		const base = v.getUint16(10);
		const covered = v.getUint8(12);
		this.expect(first + covered, now);
		if (id < this.next) return;
		const m = this.message(id, v.getUint16(14), now);
		if (m.got === m.parts.length) return;
		let s = m.spares.get(base);
		if (!s) {
			s = { first, covered, last: v.getUint16(16), rows: new Map() };
			m.spares.set(base, s);
		}
		s.rows.set(v.getUint8(13), new Uint8Array(v.buffer, 18));
		m.at = now;
		this.rebuild(m, base, s);
	}

	/** Solves for the packets of one set that did not come, once there are as many spares. */
	private rebuild(m: Message, base: number, s: Spares) {
		const missing: number[] = [];
		for (let i = 0; i < s.covered; i++)
			if (!m.parts[base + i]) missing.push(i);
		const n = missing.length;
		if (!n || s.rows.size < n) return;
		const rows = [...s.rows].slice(0, n).map(([j, bytes]) => {
			const sum = bytes.slice();
			for (let i = 0; i < s.covered; i++) {
				const part = m.parts[base + i];
				if (part) addScaled(sum, part, factor(j, i));
			}
			return { sum, by: missing.map((i) => factor(j, i)) };
		});
		for (let c = 0; c < n; c++) {
			const pivot = rows.findIndex((r, i) => i >= c && r.by[c]);
			if (pivot < 0) return;
			[rows[c], rows[pivot]] = [rows[pivot], rows[c]];
			const scale = inverse(rows[c].by[c]);
			rows[c].by = rows[c].by.map((x) => mul(x, scale));
			rows[c].sum = rows[c].sum.map((x) => mul(x, scale));
			for (let r = 0; r < n; r++) {
				const by = rows[r].by[c];
				if (r === c || !by) continue;
				rows[r].by = rows[r].by.map((x, i) => x ^ mul(rows[c].by[i], by));
				addScaled(rows[r].sum, rows[c].sum, by);
			}
		}
		missing.forEach((i, c) => {
			const whole = rows[c].sum;
			m.parts[base + i] =
				i === s.covered - 1 ? whole.subarray(0, s.last) : whole;
			m.got++;
			const gap = this.gaps.get(s.first + i);
			if (gap && !gap.tries) this.lostCount++;
			this.gaps.delete(s.first + i);
		});
		m.spares.delete(base);
	}

	private pump(now: number) {
		for (;;) {
			const m = this.messages.get(this.next);
			if (!m || m.got < m.parts.length) return;
			this.messages.delete(this.next++);
			const parts = m.parts as Uint8Array[];
			const whole = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
			let at = 0;
			for (const p of parts) {
				whole.set(p, at);
				at += p.length;
			}
			this.out.deliver(whole, Math.round(now - m.at));
			if (!this.on) return;
		}
	}

	private tick() {
		const now = performance.now();
		if (this.total && now - this.reported >= 1000) {
			this.out.reply(`l,${this.lostCount},${this.total}`);
			this.lostCount = this.total = 0;
			this.reported = now;
		}
		if (!this.gaps.size) return;
		const ask: number[] = [];
		for (const [sequence, gap] of this.gaps) {
			if (now - gap.at > Math.max(700, this.rtt * 6)) return this.giveUp();
			if (now < gap.due || ask.length >= 500) continue;
			if (!gap.tries++) this.lostCount++;
			gap.due = now + Math.max(30, this.rtt * 1.3);
			ask.push(sequence);
		}
		if (ask.length) this.out.reply(`n,${this.route},${ask.join(',')}`);
	}

	private giveUp() {
		this.messages.clear();
		this.gaps.clear();
		this.next = this.highest + 1;
		this.out.lost();
	}
}
