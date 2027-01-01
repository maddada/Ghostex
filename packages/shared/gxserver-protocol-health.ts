import type { EasyConnectCode, TailscaleCode } from './ghostex-remote-pairing';
import { GXSERVER_LOCAL_API_PORT } from './gxserver-protocol-core';
import type {
  GxserverProduct,
  GxserverProtocolVersion,
  GxserverServerId,
  GxserverLifecycleState,
  GxserverMinimalHealthResponse,
  GxserverListenerConfig,
  GxserverMigrationStatus,
} from './gxserver-protocol-core';

/**
 * tailcat is the control-plane-free remote-access sidecar gxserver supervises.
 * `token` is the address blob clients dial; it is derived from the daemon-owned
 * server key at runtime and is null until the running sidecar has published it.
 */
export interface GxserverTailcatStatus {
  installing?: boolean;
  installProgress?: string | null;
  installError?: string | null;
  enabled: boolean;
  running: boolean;
  binaryFound: boolean;
  binaryPath: string | null;
  binaryVersion: string | null;
  token: string | null;
  ports: readonly number[];
  allowedClientKeys: readonly string[];
  lastError: string | null;
}

export interface GxserverTailcatStatusResult {
  status: GxserverTailcatStatus;
}

export type GxserverTailcatStateUpdate =
  | { kind: 'setEnabled'; enabled: boolean }
  | { kind: 'setPorts'; ports: readonly number[] }
  | { kind: 'setAllowedClientKeys'; allowedClientKeys: readonly string[] };

/*
CDXC:RemotePairing 2026-09-03:
Remote access status (SSH access + Tailscale + this computer's identity) and
the pairing codes shown in Settings → Devices. The structured pairing payloads
come from `/api/remotePairingCode`, never from the raw sidecar token, so the
QR can carry the user, ports, and the one-time pairing secret.
*/
export type GxserverRemoteAccessPlatform = 'macos' | 'windows' | 'linux';

export interface GxserverRemoteSshAccessStatus {
  enabled: boolean;
  /** The SSH port that was probed (the one Easy Connect serves). */
  port: number;
  /** ISO timestamp of the probe. */
  checkedAt: string;
  /** Per-OS service detail (launchd / systemd / Windows service state). */
  detail: string | null;
  /** Linux only: whether the OpenSSH server is installed (absent elsewhere). */
  installed?: boolean;
  /** Linux only, while it is not installed: this distribution's install command. */
  installCommand?: string;
}

export interface GxserverRemoteTailscaleStatus {
  installed: boolean;
  running: boolean;
  /** Signed-in login name, or the tailnet name when the login is unknown. */
  account: string | null;
  /** MagicDNS name without the trailing dot. */
  magicDnsName: string | null;
  /** First Tailscale IP (100.x.y.z). */
  ip: string | null;
  /** Whether this node runs Tailscale SSH; null when Tailscale is not running. */
  sshEnabled: boolean | null;
  /** What `tailscale status --json` printed when it could not report a status; absent when it answered. */
  probeError?: string;
}

export interface GxserverRemoteAccessStatus {
  computerName: string;
  username: string;
  platform: GxserverRemoteAccessPlatform;
  ssh: GxserverRemoteSshAccessStatus;
  tailscale: GxserverRemoteTailscaleStatus;
}

export type GxserverEnableSshAccessOutcome = 'enabled' | 'cancelled' | 'failed';

export interface GxserverEnableSshAccessResult {
  outcome: GxserverEnableSshAccessOutcome;
  message: string | null;
  /** SSH status re-read after the enable attempt. */
  ssh: GxserverRemoteSshAccessStatus;
}

export interface GxserverRemotePairingCodeParams {
  /**
   * The Easy Connect QR is on screen: while "Only paired devices can connect" is on, lift the
   * allow-list so a new phone can pair; it returns 60 seconds after the last such ask.
   */
  openTunnel?: boolean;
}

export interface GxserverRemotePairingCodeResult {
  /*
   * `payload` is what the QR carries: the encoded code wrapped in `PAIRING_LINK_PREFIX`
   * (`https://ghostex.dev/pair#ghostex-ec1:…`) so a phone's system camera opens the app. `text` is
   * the bare code Copy as text gives, which every phone and computer reads (2026-10-27).
   * `readPairingCode` reads both.
   */
  /** Present only while Easy Connect is running with a published address. */
  easyConnect?: { payload: string; text: string; code: EasyConnectCode };
  /** Present only while Tailscale is running with a MagicDNS name or IP. */
  tailscale?: { payload: string; text: string; code: TailscaleCode };
}

export interface GxserverPairedDevice {
  id: string;
  name: string;
  platform: string;
  pairedAt: string;
  lastSeenAt: string | null;
  sshKeyFingerprint: string;
  /** The phone's Easy Connect client key; null for a phone paired by an older Ghostex app. */
  tailcatClientKey: string | null;
  /**
   * `paired`, or `legacy`: paired before 11.0.1, with no access left, listed until it pairs again
   * or is removed (GitHub #495). Absent from an older Ghostex.
   */
  status?: 'paired' | 'legacy';
  /** The device key its token is bound to (pairing v2). */
  deviceKeyId?: string | null;
  /** When its device token lapses unless the device key renews it. */
  tokenExpiresAt?: string | null;
}

/** A phone waiting for the owner's approval, with the words both screens show (pairing v2). */
export interface GxserverPendingDevice {
  id: string;
  name: string;
  platform: string;
  words: readonly string[];
  /** The `pairingApproveDevice` approval request to approve (signed) or deny. */
  approvalId: string;
  requestedAtMs: number;
  expiresAtMs: number;
}

// M2 (paired devices + pairing registration): served by
// `server/src/remote_access/{paired_devices,pair_device}.rs`.
export interface GxserverPairedDevicesResult {
  devices: readonly GxserverPairedDevice[];
  pending?: readonly GxserverPendingDevice[];
}

export interface GxserverRemovePairedDeviceParams {
  deviceId: string;
}

export interface GxserverRemovePairedDeviceResult {
  devices: readonly GxserverPairedDevice[];
  pending?: readonly GxserverPendingDevice[];
}

export interface GxserverPairDeviceParams {
  secret: string;
  deviceName: string;
  platform: string;
  sshPublicKey: string;
  tailcatClientKey?: string;
  /** Pairing v2: the phone's P-256 device key (`ecdsaP256Sha256`, 65-byte point, base64). */
  deviceKey: { algorithm: 'ecdsaP256Sha256'; publicKey: string };
  /** The phone's biometric-locked approver key, enrolled when the pairing is approved. */
  approverKey?: { algorithm: string; publicKey: string; presence: string };
}

/** Pairing v2: the phone is Pending until the owner compares the words and approves. */
export interface GxserverPairDeviceResult {
  status: 'pending';
  pendingId: string;
  words: readonly string[];
  expiresAtMs: number;
  user: string;
  computerName: string;
}

/** `/api/pairingStatus`, `/api/cancelPairing` and `/api/renewDeviceToken`: signed by the device key. */
export interface GxserverSignedDeviceAsk {
  /** `pendingId` (pairingStatus, cancelPairing) or `deviceId` (renewDeviceToken). */
  pendingId?: string;
  deviceId?: string;
  timestampMs: number;
  /** ASN.1 DER ECDSA P-256 signature, base64, over the payload in packages/gx-protocol/src/pairing.rs. */
  signature: string;
}

export interface GxserverPairingStatusResult {
  status: 'pending' | 'approved' | 'denied' | 'expired';
  deviceId?: string;
  /** The phone's own API token, bound to its device key; only its hash is stored. */
  deviceApiToken?: string;
  deviceTokenExpiresAtMs?: number;
  user?: string;
  computerName?: string;
  easyConnectAddresses?: unknown;
}

export interface GxserverRenewDeviceTokenResult {
  deviceId: string;
  deviceApiToken: string;
  deviceTokenExpiresAtMs: number;
}

export interface GxserverPairedDeviceSeenParams {
  deviceId: string;
}

export interface GxserverPairedDeviceSeenResult {
  device: GxserverPairedDevice;
}

export interface GxserverServerHealthResponse extends GxserverMinimalHealthResponse {
  buildIdentity: string;
  capabilities: readonly string[];
  listeners: {
    local: GxserverListenerConfig;
    remote: GxserverListenerConfig;
  };
  migration: GxserverMigrationStatus;
  pid: number;
  port: typeof GXSERVER_LOCAL_API_PORT;
  serverId: GxserverServerId;
  startedAt: string;
  tools: readonly GxserverToolCapabilityStatus[];
  /** Set while no thread is free for blocking work, so chats can't be read or sent. */
  blockingPoolFullMs?: number;
}

export type GxserverToolName = 'zmx' | 'bd';
export type GxserverToolAvailability = 'available' | 'missing' | 'notExecutable' | 'unsupported';
export type GxserverToolResolutionSource = 'devSubmodule' | 'appResource' | 'gxserverBundle';

export interface GxserverToolCapabilityStatus {
  availability: GxserverToolAvailability;
  candidatePaths?: readonly string[];
  capability: 'zmxLifecycle' | 'beadsProjectBoard' | 'deferred';
  executablePath?: string;
  guidance?: string;
  message: string;
  source?: GxserverToolResolutionSource;
  tool: GxserverToolName;
}

export interface GxserverRuntimeMetadata {
  buildIdentity: string;
  pid: number;
  port: typeof GXSERVER_LOCAL_API_PORT;
  protocolVersion: GxserverProtocolVersion;
  serverId: GxserverServerId;
  startedAt: string;
  version: string;
}

export interface GxserverStatusResponse {
  health?: GxserverServerHealthResponse;
  metadata?: GxserverRuntimeMetadata;
  message: string;
  ok: boolean;
  product: GxserverProduct;
  state: GxserverLifecycleState;
}

export interface GxserverProtocolMismatch {
  actualProtocolVersion: unknown;
  expectedProtocolVersion: GxserverProtocolVersion;
  message: string;
  product: GxserverProduct;
}
