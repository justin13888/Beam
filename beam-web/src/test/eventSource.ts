import { act } from "@testing-library/react";
import { afterEach, beforeEach, vi } from "vitest";
import type { AdminEvent } from "./factories";

/**
 * A browser `EventSource` a test drives by hand; jsdom has none, and what
 * matters here -- a stream that opens, drops, or is refused -- is the
 * browser's side of the wire.
 */
export class FakeEventSource {
	static readonly CONNECTING = 0;
	static readonly OPEN = 1;
	static readonly CLOSED = 2;
	static instances: FakeEventSource[] = [];

	readyState = FakeEventSource.CONNECTING;
	onopen: (() => void) | null = null;
	onerror: (() => void) | null = null;
	onmessage: ((event: { data: string }) => void) | null = null;
	readonly url: string;
	readonly withCredentials: boolean;

	constructor(url: string, options?: { withCredentials?: boolean }) {
		this.url = url;
		this.withCredentials = options?.withCredentials ?? false;
		FakeEventSource.instances.push(this);
	}

	/** The one stream a page should be holding now. */
	static current(): FakeEventSource {
		const open = FakeEventSource.instances.filter(
			(source) => source.readyState !== FakeEventSource.CLOSED,
		);
		if (open.length !== 1) {
			throw new Error(`expected one live stream, found ${open.length}`);
		}
		return open[0];
	}

	close() {
		this.readyState = FakeEventSource.CLOSED;
	}

	/** The server answered 200. */
	open() {
		this.readyState = FakeEventSource.OPEN;
		act(() => this.onopen?.());
	}

	/** The connection dropped; the browser is reconnecting by itself. */
	drop() {
		this.readyState = FakeEventSource.CONNECTING;
		act(() => this.onerror?.());
	}

	/** The server answered something other than 200; the browser gives up. */
	refuse() {
		this.readyState = FakeEventSource.CLOSED;
		act(() => this.onerror?.());
	}

	send(event: AdminEvent) {
		this.sendRaw(JSON.stringify(event));
	}

	sendRaw(data: string) {
		act(() => this.onmessage?.({ data }));
	}
}

/** Give every test in the calling file a fresh fake `EventSource`. */
export function stubEventSource() {
	beforeEach(() => {
		FakeEventSource.instances = [];
		vi.stubGlobal("EventSource", FakeEventSource);
	});
	afterEach(() => {
		vi.unstubAllGlobals();
	});
}
