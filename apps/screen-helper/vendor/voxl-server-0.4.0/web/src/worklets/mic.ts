// Microphone capture: posts 20 ms mono Float32 chunks (960 samples at 48 kHz). A `flush` message
// from the page posts the part of a chunk captured so far, so a release sends its last words
// instead of leaving up to 20 ms in here.
class MicCapture extends AudioWorkletProcessor {
	private buf = new Float32Array(960);
	private n = 0;

	constructor() {
		super();
		this.port.onmessage = (e: MessageEvent) => {
			if (e.data !== 'flush') return;
			const part = this.buf.slice(0, this.n);
			this.n = 0;
			this.port.postMessage({ flushed: part }, [part.buffer]);
		};
	}

	process(inputs: Float32Array[][]) {
		const ch = inputs[0] && inputs[0][0];
		if (!ch) return true;
		for (let i = 0; i < ch.length; i++) {
			this.buf[this.n++] = ch[i];
			if (this.n === this.buf.length) {
				this.port.postMessage(this.buf, [this.buf.buffer]);
				this.buf = new Float32Array(960);
				this.n = 0;
			}
		}
		return true;
	}
}
registerProcessor('mic-capture', MicCapture);
