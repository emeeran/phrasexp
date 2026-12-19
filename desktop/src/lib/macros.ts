// Shared macro helpers used by both the spellcheck/picker Popup and the main Test panel.

import type { AiAction, InputKind, Phrase } from "./types";
import { argPromptFor, paramTokens } from "./aiArgs";

export interface InputField {
  field: string;
  /** Human label shown instead of the field name (cite prompts, mostly). */
  label?: string;
  /** Hint shown in an empty text field (AI-action tokens, mostly). */
  placeholder?: string;
  kind: InputKind;
  options: string[];
}

/** Does the phrase reference an AI action? Callers then load the action list so
 *  `fieldsOf` can ask for the action's interactive tokens. */
export function usesAiAction(p: Phrase): boolean {
  return p.body.some((seg) => seg.type === "macro" && seg.macro.type === "aiaction");
}

/** Collect a phrase's inputform field definitions, in body order. A `{cite}`
 *  macro with a blank source joins the prompt once (field `cite`) — the
 *  prompt-once pattern the inputform flow already provides. An AI-action macro
 *  whose template has interactive tokens ({length}, {language}…) adds one text
 *  field per token, named after it — the Rust side reads the answer from the
 *  same key, and an inputform field of the same name answers it too. */
export function fieldsOf(p: Phrase, aiActions: AiAction[] = []): InputField[] {
  const out: InputField[] = [];
  for (const seg of p.body) {
    if (seg.type === "macro" && seg.macro.type === "inputform") {
      out.push({
        field: seg.macro.field,
        kind: (seg.macro.kind ?? "text") as InputKind,
        options: seg.macro.options ?? [],
      });
    } else if (seg.type === "macro" && seg.macro.type === "cite" && !seg.macro.source.trim()) {
      out.push({ field: "cite", label: "Citation — DOI, URL, or title", kind: "text", options: [] });
    } else if (seg.type === "macro" && seg.macro.type === "aiaction") {
      const actionId = seg.macro.action_id;
      const action = aiActions.find((a) => a.id === actionId);
      for (const token of action ? paramTokens(action.prompt_template) : []) {
        if (out.some((f) => f.field === token)) continue;
        const ask = argPromptFor(token);
        out.push({
          field: token,
          label: `${action!.name} — ${ask.label}`,
          placeholder: ask.placeholder,
          kind: "text",
          options: [],
        });
      }
    }
  }
  return out;
}

/** Default value for each field: checkbox → "false", select → first option, text → "". */
export function defaultsFor(fields: InputField[]): Record<string, string> {
  const d: Record<string, string> = {};
  for (const f of fields) {
    d[f.field] = f.kind === "checkbox" ? "false" : f.kind === "select" ? f.options[0] ?? "" : "";
  }
  return d;
}
