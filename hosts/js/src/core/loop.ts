// Drives the kernel state machine. It decides nothing itself, so the same protocol runs in
// Node, Electron and browsers; only the transport differs.

export interface Kernel {
  call(op: string, args?: Record<string, unknown>): any;
}

export interface LlmCall {
  id: string;
  model: string;
  fallbacks: string[];
  system: string;
  prompt: string;
  max_tokens: number;
  seat: number;
  kind: string;
}

export interface Reply {
  text: string;
  input: number;
  output: number;
  local: boolean;
  // The model that answered, if the spec was a stand-in such as ollama:auto.
  model?: string;
  // The provider stopped at its output limit.
  truncated?: boolean;
}

export type Transport = (model: string, call: LlmCall, signal?: AbortSignal) => Promise<Reply>;

export interface Seat {
  model: string;
  title: string;
  fallbacks?: string[];
}

export interface CriterionWeights {
  evidence?: number;
  risk?: number;
  feasibility?: number;
}

export interface CouncilOptions {
  question: string;
  seats: Seat[];
  chair: { model: string; fallbacks?: string[] };
  options?: string[];
  limits?: { max_tokens?: number; agree_confidence?: number; clear_share?: number; mode?: 'fast' | 'auto' | 'thorough'; weights?: CriterionWeights };
  signal?: AbortSignal;
  // Longest wait for one model call before its fallback is tried. Default 10 minutes.
  timeoutMs?: number;
  onEvent?: (ev: any) => void;
  onUsage?: (model: string, input: number, output: number, kind: string) => void;
}

export function estimateCouncil(kernel: Kernel, question: string, seats: number): number {
  const probe = kernel.call('council_step', {
    start: {
      question,
      seats: Array.from({ length: Math.max(seats, 2) }, () => ({ model: 'x', title: '', fallbacks: [] })),
      chair: { model: 'x', fallbacks: [] },
      options: [],
      limits: {}
    }
  });
  return probe.state.worst_case;
}

export function preflightCouncil(kernel: Kernel, question: string, seats: (string | Seat)[] | number, limits: CouncilOptions['limits'] = {}): any {
  return kernel.call('preflight', { question, seats, mode: limits?.mode || 'auto', limits: limits || {} });
}

const isCount = (n: unknown): n is number => typeof n === 'number' && Number.isFinite(n) && n > 0;

// Runs one call with a deadline. The deadline holds even if the transport ignores its signal.
async function withDeadline(transport: Transport, model: string, call: LlmCall, o: CouncilOptions): Promise<Reply> {
  const ms = o.timeoutMs ?? 600000;
  const controller = new AbortController();
  const cancel = () => controller.abort();
  o.signal?.addEventListener('abort', cancel, { once: true });
  let timer: any;
  try {
    const late = new Promise<never>((_, reject) => {
      timer = setTimeout(() => { reject(new Error('no answer after ' + Math.round(ms / 1000) + ' s')); controller.abort(); }, ms);
      controller.signal.addEventListener('abort', () => reject(new Error('aborted')), { once: true });
    });
    return await Promise.race([transport(model, call, controller.signal), late]);
  } finally {
    clearTimeout(timer);
    o.signal?.removeEventListener('abort', cancel);
  }
}

async function perform(kernel: Kernel, call: LlmCall, transport: Transport, o: CouncilOptions): Promise<any> {
  const chain = [call.model, ...(call.fallbacks || [])];
  let last = '';
  // A reply that cannot be used still costs its tokens.
  let input = 0;
  let output = 0;
  for (let i = 0; i < chain.length; i++) {
    if (o.signal?.aborted) return { id: call.id, error: 'aborted' };
    try {
      const reply = await withDeadline(transport, chain[i], call, o);
      const text = String(reply.text || '');
      // Limits work from these numbers, so a reply that reports none is counted by estimate.
      const usedIn = isCount(reply.input) ? reply.input : kernel.call('estimate', { text: call.system + call.prompt }).tokens;
      const usedOut = isCount(reply.output) ? reply.output : kernel.call('estimate', { text }).tokens;
      input += usedIn;
      output += usedOut;
      o.onUsage?.(chain[i], usedIn, usedOut, call.kind);
      if (!text.trim()) throw new Error(chain[i] + ': empty reply');
      return { id: call.id, text, model: reply.model || chain[i], in: input, out: output, truncated: reply.truncated === true };
    } catch (err: any) {
      last = String(err?.message || err);
      if (i + 1 < chain.length && !o.signal?.aborted) {
        o.onEvent?.({ type: 'fallback', seat: call.seat, from: chain[i], to: chain[i + 1], reason: last.slice(0, 120) });
      }
    }
  }
  return { id: call.id, error: last, in: input, out: output };
}

export async function runCouncil(kernel: Kernel, transport: Transport, o: CouncilOptions): Promise<any> {
  const max = o.limits?.max_tokens;
  // JSON turns NaN and Infinity into null, which the kernel would read as "no limit".
  if (max !== undefined && !(Number.isFinite(max) && max >= 0)) throw new Error('limits.max_tokens must be a number from 0 (no limit) up');
  let step = kernel.call('council_step', {
    start: {
      question: o.question,
      seats: o.seats.map((s, i) => ({ model: s.model, title: s.title, lens: i, fallbacks: s.fallbacks || [] })),
      chair: { model: o.chair.model, fallbacks: o.chair.fallbacks || [] },
      options: o.options || [],
      limits: o.limits || {}
    }
  });
  if (step.error) throw new Error(step.error);
  while (true) {
    for (const ev of step.events || []) o.onEvent?.(ev);
    if (step.done) return step.result;
    if (o.signal?.aborted) throw new Error('aborted');
    // Calls in a stage are independent, so they run at the same time. The stage takes as long as
    // its slowest model, not the sum of all of them.
    const results = await Promise.all(step.calls.map((c: LlmCall) => perform(kernel, c, transport, o)));
    // A cancelled run has no result, not a failed one.
    if (o.signal?.aborted) throw new Error('aborted');
    step = kernel.call('council_step', { state: step.state, results });
  }
}
