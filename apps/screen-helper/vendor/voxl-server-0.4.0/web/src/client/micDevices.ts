/** An audio input the page can see, as `deviceId|groupId` (sorted lists compare as sets). */
export type AudioInputKey = string;

/** The audio inputs the page may see now, or `null` when the browser cannot list them. */
export async function listAudioInputs(): Promise<AudioInputKey[] | null> {
	try {
		const devices = await navigator.mediaDevices?.enumerateDevices?.();
		if (!devices) return null;
		return devices
			.filter((d) => d.kind === 'audioinput' && d.deviceId !== '')
			.map((d) => `${d.deviceId}|${d.groupId}`)
			.sort();
	} catch {
		return null;
	}
}

/**
 * Whether a `devicechange` changed the inputs a capture records from: a headset put on, or the
 * input in use taken away. `before` is the list taken when the capture opened.
 *
 * CDXC:RemoteScreen 2026-12-22 WHY: Safari fires `devicechange` right after a successful getUserMedia because the inputs the page may see were filtered before, not because a device came or went (w3c/mediacapture-main#688). Without filtering that initial event, a press made while the panel's capture opened was stopped as a "route change" 0.1 s after its first word went out; only the next press stayed.
 */
export function audioInputsChanged(
	before: AudioInputKey[] | null,
	after: AudioInputKey[] | null
): boolean {
	if (before === null || after === null) return true;
	// The inputs were not shown yet when the capture opened: this event shows them.
	if (before.length === 0) return false;
	return before.length !== after.length || before.some((key, i) => key !== after[i]);
}
