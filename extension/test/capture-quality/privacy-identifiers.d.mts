export interface LocalIdentifierSources {
  env?: Record<string, string | undefined>;
  homedir?: string;
  userInfo?: { username?: string } | null;
  worktreeRoot?: string;
}

export function deriveLocalUserIdentifiers(sources?: LocalIdentifierSources): string[];
export function localUserIdentifiers(worktreeRoot?: string): string[];
export function containsLocalUserIdentifier(text: string, identifiers?: string[]): boolean;
export function privacyIdentifierFinding(raw: string, identifiers?: string[]): string | null;
export function evidenceIdentifierFinding(text: string, identifiers?: string[]): string | null;
