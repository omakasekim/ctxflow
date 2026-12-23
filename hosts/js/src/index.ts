// Public API of the JS host: load the kernel, build a transport, run a council.
export { runCouncil, estimateCouncil, preflightCouncil } from './core/loop.ts';
export { makeTransport, parseModel, isLocalModel, ProviderError } from './adapters/providers.ts';

export async function loadKernel(bytes: BufferSource): Promise<{ call(op: string, args?: Record<string, unknown>): any }> {
  const { instance } = await WebAssembly.instantiate(bytes);
  const e: any = instance.exports;
  // Addresses above 2 GB arrive as negative numbers.
  const address = (n: number) => n >>> 0;
  const enc = new TextEncoder();
  const dec = new TextDecoder();
  return {
    call(op: string, args: Record<string, unknown> = {}) {
      e.reset();
      const data = enc.encode(JSON.stringify({ op, ...args }));
      const ptr = address(e.alloc(data.length));
      if (!ptr) throw new Error('kernel: out of memory');
      new Uint8Array(e.memory.buffer, ptr, data.length).set(data);
      const packed = BigInt.asUintN(64, e.call(ptr, data.length));
      const start = Number(packed >> 32n);
      const len = Number(packed & 0xffffffffn);
      return JSON.parse(dec.decode(new Uint8Array(e.memory.buffer, start, len)));
    }
  };
}

// Removes credentials with the kernel, then anything else the caller's scanner covers.
export function makeScrubber(kernel: { call(op: string, args?: Record<string, unknown>): any }, extra?: (t: string) => { text: string; removed: number }) {
  return (text: string) => {
    const a = kernel.call('redact', { text });
    const b = extra ? extra(a.text) : { text: a.text, removed: 0 };
    return { text: b.text, removed: a.map.length + b.removed };
  };
}

// Shortens long code, logs and repeats. Keep `stubs` ({ id, kind, body }): restoreText needs them.
export function compressText(kernel: { call(op: string, args?: Record<string, unknown>): any }, text: string, limits: { code_max?: number; log_max?: number } = {}) {
  return kernel.call('compress', { text, ...limits });
}

// The exact inverse of compressText. Throws instead of returning a text that is not complete.
export function restoreText(kernel: { call(op: string, args?: Record<string, unknown>): any }, text: string, stubs: Array<{ id: string; body: string }>): string {
  const archive = Object.fromEntries(stubs.map((s) => [s.id, s.body]));
  const r = kernel.call('expand', { text, archive, max_depth: 1 });
  if (r.missing.length) throw new Error('missing originals: ' + r.missing.join(', '));
  if (r.truncated) throw new Error('the text is over the expansion limit');
  return r.text;
}

export function expandRefs(kernel: { call(op: string, args?: Record<string, unknown>): any }, text: string, archive: Record<string, string>, only?: string[]) {
  return kernel.call('expand', { text, archive, only: only || [] });
}

export function unredactText(kernel: { call(op: string, args?: Record<string, unknown>): any }, text: string, map: Array<{ mark: string; value: string }>) {
  return kernel.call('unredact', { text, map });
}
