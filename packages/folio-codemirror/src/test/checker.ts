/**
 * A checker for tests whose answers the test hands out.
 */
import type { CheckFinding, CheckSegment, DiagnosticKind, FolioHost } from '../index';

export interface CheckCall {
  segments: CheckSegment[];
  signal: AbortSignal;
  partial(findings: CheckFinding[]): void;
  done(findings: CheckFinding[]): void;
}

export function fakeChecker() {
  const calls: CheckCall[] = [];
  const check: NonNullable<FolioHost['check']> = (segments, signal, partial) =>
    new Promise((done) => calls.push({ segments, signal, partial, done }));
  return { calls, check };
}

/** A finding over the first `word` of `segment`. */
export function checkFinding(segment: CheckSegment, word: string, kind: DiagnosticKind): CheckFinding {
  const from = segment.from + segment.text.indexOf(word);
  return { from, to: from + word.length, kind, message: kind, replacements: ['the'], source: 'test' };
}
