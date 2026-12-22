// Ghostex: the connection behind the direct route (src/direct/mod.rs), a WebRTC data channel the
// server asks for when this viewer is far away. Its packets go to the worker as they come. When it
// can't be opened, nothing changes: the picture keeps coming over the WebSocket.
import type { App } from './app';

export interface DirectLink {
	/** The server asks for the route; `stun` tells each side its address as the internet sees it. */
	ask(stun: string[]): void;
	answer(sdp: string): void;
	send(line: string): void;
	close(): void;
}

export function createDirect(app: App): DirectLink {
	let pc: RTCPeerConnection | null = null;
	let channel: RTCDataChannel | null = null;

	function close() {
		if (!pc) return;
		const old = pc;
		pc = channel = null;
		old.close();
		app.send('dx');
	}

	return {
		ask(stun) {
			close();
			if (typeof RTCPeerConnection === 'undefined') return;
			const mine = new RTCPeerConnection({
				iceServers: stun.length ? [{ urls: stun }] : [],
			});
			pc = mine;
			channel = mine.createDataChannel('picture', {
				ordered: false,
				maxRetransmits: 0,
			});
			channel.binaryType = 'arraybuffer';
			channel.addEventListener('message', (e: MessageEvent<ArrayBuffer>) => {
				if (pc === mine)
					app.post({ t: 'directPacket', d: e.data }, [e.data]);
			});
			mine.addEventListener('icecandidate', (e) => {
				if (pc === mine && e.candidate?.candidate)
					app.send(`dc,${e.candidate.candidate}`);
			});
			mine.addEventListener('connectionstatechange', () => {
				if (pc === mine && mine.connectionState === 'failed') close();
			});
			mine
				.createOffer()
				.then(async (offer) => {
					if (pc !== mine) return;
					// The offer goes first: addresses are found only once it is set.
					app.send(`do,${offer.sdp}`);
					await mine.setLocalDescription(offer);
				})
				.catch(close);
		},
		answer(sdp) {
			pc?.setRemoteDescription({ type: 'answer', sdp }).catch(close);
		},
		send(line) {
			if (channel?.readyState === 'open') channel.send(line);
		},
		close,
	};
}
