export interface JsSkillMeta {
  name: string;
  description: string;
  whenToUse?: string;
  disableModelInvocation: boolean;
  filePath: string;
}

export interface JsSkillScanReport {
  skills: JsSkillMeta[];
  skipped: string[];
}

export interface JsTurnResult {
  finalText: string;
  promptTokens: number;
  completionTokens: number;
  totalTokens: number;
}

export function getErrorCodes(): string[];

export function listProviderPresetsJson(): string;

export function sessionConfigFromPresetJson(
  presetId: string,
  apiKey: string,
  modelOverride?: string | null,
  baseUrlOverride?: string | null,
  systemPrompt?: string,
): string;

export function scanSkills(cwd?: string | null, configDir?: string | null): JsSkillScanReport;

export class HearthNodeSession {
  constructor(configJson: string);
  static fromSnapshot(snapshotJson: string): HearthNodeSession;
  registerSkillMarkdown(markdown: string): Promise<string | null>;
  loadSkills(cwd?: string | null, configDir?: string | null): Promise<number>;
  attachMcpStdio(
    serverName: string,
    program: string,
    args: string[],
    defaultRisk?: 'read_only' | 'write' | 'high' | null,
  ): Promise<number>;
  registerJsTool(specJson: string, onToolRequest: (eventJson: string) => void): Promise<void>;
  runTurn(
    prompt: string,
    onEvent: (eventJson: string) => void,
    autoApprove?: boolean | null,
  ): Promise<JsTurnResult>;
  runTurnParts(
    partsJson: string,
    onEvent: (eventJson: string) => void,
    autoApprove?: boolean | null,
  ): Promise<JsTurnResult>;
  resolveApproval(callId: string, approved: boolean, reason?: string | null): boolean;
  resolveUserAnswer(questionId: string, answer: string): boolean;
  resolveToolResult(callId: string, outputJson: string, isError: boolean): boolean;
  steer(message: string): Promise<void>;
  followup(message: string): Promise<void>;
  popFollowup(): Promise<string | null>;
  setMode(mode: 'normal' | 'plan'): Promise<void>;
  applyCompaction(summary: string, keepRecentTurns?: number | null): Promise<number>;
  cancel(): Promise<void>;
  snapshotJson(): Promise<string>;
  shutdown(): Promise<void>;
}
