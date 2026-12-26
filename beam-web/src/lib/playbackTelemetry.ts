/**
 * Playback telemetry: what started, what failed to start, what rebuffered and
 * what switched version, batched to `POST /v1/telemetry/playback` (ADR-0019).
 *
 * The browser counterpart of `beam-client-core/src/telemetry.rs` and the
 * Android player's `TelemetryRecorder`, with their rules: at most 50 events a
 * request, stop for the session on a 409, drop a batch the server refuses,
 * put back one that could not be delivered. The queue is never stored: it
 * would be a list of what the viewer played.
 */
import type { components } from "@/api.gen";
import { apiClient } from "@/lib/apiClient";
import type { RejectionReason } from "@/lib/playback-capability";
import { isPermanentRefusal } from "@/lib/progressReporter";

type Schemas = components["schemas"];
type Batch = Schemas["PlaybackTelemetryBatch"];
type ClientKind = Schemas["PlaybackClientKind"];
type FailureReason = Schemas["PlaybackFailureReason"];
export type SwitchTrigger = Schemas["PlaybackSwitchTrigger"];

/** The server's own limit on a batch, across its four lists. */
export const MAX_EVENTS_PER_REQUEST = 50;

/** The most events held between flushes; the oldest go first. */
export const MAX_PENDING_EVENTS = 10 * MAX_EVENTS_PER_REQUEST;

/** The longest rebuffer the server accepts: ten minutes. */
export const MAX_REBUFFER_MS = 600_000;

export type PlaybackEvent =
	| { list: "starts"; event: Schemas["PlaybackStartEvent"] }
	| { list: "start_failures"; event: Schemas["PlaybackStartFailureEvent"] }
	| { list: "rebuffers"; event: Schemas["PlaybackRebufferEvent"] }
	| { list: "source_switches"; event: Schemas["PlaybackSourceSwitchEvent"] };

/** Events waiting to be reported. */
export class TelemetryQueue {
	#events: PlaybackEvent[] = [];
	#disabled = false;

	/** Hold an event, and say how many wait; none once telemetry is off. */
	record(event: PlaybackEvent): number {
		if (this.#disabled) return 0;
		this.#events.push(event);
		this.#trim();
		return this.#events.length;
	}

	/** Take the next request's worth, oldest first. */
	takeBatch(): PlaybackEvent[] {
		return this.#events.splice(0, MAX_EVENTS_PER_REQUEST);
	}

	/** Put back a batch that was not delivered, ahead of anything newer. */
	restore(batch: PlaybackEvent[]): void {
		if (this.#disabled) return;
		this.#events = [...batch, ...this.#events];
		this.#trim();
	}

	/** The server said telemetry is off: stop until the page reloads. */
	disable(): void {
		this.#disabled = true;
		this.#events = [];
	}

	get size(): number {
		return this.#events.length;
	}

	#trim(): void {
		if (this.#events.length > MAX_PENDING_EVENTS) {
			this.#events = this.#events.slice(-MAX_PENDING_EVENTS);
		}
	}
}

/** The request body for one batch; a list with nothing in it is omitted. */
export function batchBody(
	clientKind: ClientKind,
	events: readonly PlaybackEvent[],
): Batch {
	const body: Batch = { client_kind: clientKind };
	for (const entry of events) {
		switch (entry.list) {
			case "starts":
				body.starts = [...(body.starts ?? []), entry.event];
				break;
			case "start_failures":
				body.start_failures = [...(body.start_failures ?? []), entry.event];
				break;
			case "rebuffers":
				body.rebuffers = [...(body.rebuffers ?? []), entry.event];
				break;
			case "source_switches":
				body.source_switches = [...(body.source_switches ?? []), entry.event];
				break;
		}
	}
	return body;
}

/** Which browser family this is, as coarsely as the server counts it. */
export function browserFamily(userAgent: string): ClientKind {
	// Every iOS browser is WebKit and decodes as Safari does, whatever it calls
	// itself; and Chromium's own string claims Safari, so it is asked first.
	if (/iPhone|iPad|iPod/.test(userAgent)) return "web_safari";
	if (/Chrom(e|ium)\//.test(userAgent)) return "web_chromium";
	if (/Firefox\//.test(userAgent)) return "web_firefox";
	if (/Safari\//.test(userAgent)) return "web_safari";
	return "web_other";
}

/** What a capability rejection is counted as: the core's
 * `RejectionReason::failure_reason`. */
export function rejectionFailureReason(reason: RejectionReason): FailureReason {
	switch (reason) {
		case "disc_structure":
		case "transport_stream":
		case "container_unsupported":
			return "container";
		case "no_video_stream":
		case "video_codec_unsupported":
			return "video_codec";
		case "audio_codec_unsupported":
			return "audio_codec";
	}
}

/** Sends one batch, answering its HTTP status, or null for no answer. */
export type SendBatch = (
	body: Batch,
	options: { keepalive: boolean },
) => Promise<number | null>;

async function postBatch(
	body: Batch,
	{ keepalive }: { keepalive: boolean },
): Promise<number | null> {
	try {
		const { response } = await apiClient.POST("/v1/telemetry/playback", {
			body,
			credentials: "include",
			keepalive,
		});
		return response.status;
	} catch {
		return null;
	}
}

/**
 * Turns what the player saw into events.
 *
 * Owns which phase of a file's life an observation belongs to: until a file
 * first plays, a failure is a failure to start and a stall is part of
 * starting; after it, a stall is a rebuffer and a failure is not counted. A
 * report never interrupts a viewer, so nothing here throws.
 */
export class TelemetryRecorder {
	#fileId: string | null = null;
	#hasStarted = false;
	#hasFailed = false;

	constructor(
		private readonly queue: TelemetryQueue,
		private readonly clientKind: ClientKind,
		private readonly send: SendBatch = postBatch,
	) {}

	/** A different file is about to be loaded. */
	begin(fileId: string): void {
		this.#fileId = fileId;
		this.#hasStarted = false;
		this.#hasFailed = false;
	}

	/** Playback moved on to another part of the same source: not a new start. */
	partChanged(fileId: string): void {
		if (this.#fileId !== null) this.#fileId = fileId;
	}

	/** The file is playing. Counted once per file. */
	started(audioTrackIndex: number | null): void {
		if (this.#fileId === null || this.#hasStarted || this.#hasFailed) return;
		this.#hasStarted = true;
		this.#record({
			list: "starts",
			event: { file_id: this.#fileId, audio_track_index: audioTrackIndex },
		});
	}

	/** The player failed. Counted only before the file has played. */
	failed(isNetwork: boolean): void {
		if (this.#fileId === null || this.#hasStarted || this.#hasFailed) return;
		this.#hasFailed = true;
		this.#record({
			list: "start_failures",
			event: {
				file_id: this.#fileId,
				reason: isNetwork ? "network" : "other",
				stage: "playback",
			},
		});
	}

	/** The viewer asked for the same file again after it failed: another
	 * attempt to start, unless it had already played. */
	retried(): void {
		this.#hasFailed = false;
	}

	/** The capability check found nothing to play, before anything loaded. */
	rejected(fileId: string, reason: RejectionReason): void {
		this.#record({
			list: "start_failures",
			event: {
				file_id: fileId,
				reason: rejectionFailureReason(reason),
				stage: "preflight",
			},
		});
	}

	/** A stall ended, after `durationMs`. */
	stalled(durationMs: number): void {
		const duration = Math.min(Math.round(durationMs), MAX_REBUFFER_MS);
		if (this.#fileId === null || !this.#hasStarted || duration < 1) return;
		this.#record({
			list: "rebuffers",
			event: { file_id: this.#fileId, duration_ms: duration },
		});
	}

	/** Playback is moving to another version. Reloading one is not a switch. */
	switched(from: string, to: string, trigger: SwitchTrigger): void {
		if (from === to) return;
		this.#record({
			list: "source_switches",
			event: { from_file_id: from, to_file_id: to, trigger },
		});
	}

	/** Send what is waiting: playback paused, ended, or the page is going. */
	async flush({ keepalive = false } = {}): Promise<void> {
		for (
			let batch = this.queue.takeBatch();
			batch.length > 0;
			batch = this.queue.takeBatch()
		) {
			const status = await this.send(batchBody(this.clientKind, batch), {
				keepalive,
			});
			if (status === 409) {
				this.queue.disable();
				return;
			}
			if (status === null || (status >= 400 && !isPermanentRefusal(status))) {
				this.queue.restore(batch);
				return;
			}
		}
	}

	#record(event: PlaybackEvent): void {
		// A request's worth goes now: the next pause may be hours away.
		if (this.queue.record(event) >= MAX_EVENTS_PER_REQUEST) void this.flush();
	}
}

/** One queue for the page's life, so a 409 is heeded until it reloads. */
const sessionQueue = new TelemetryQueue();

/** A recorder for one player on this page. */
export function createTelemetryRecorder(): TelemetryRecorder {
	return new TelemetryRecorder(
		sessionQueue,
		browserFamily(navigator.userAgent),
	);
}
