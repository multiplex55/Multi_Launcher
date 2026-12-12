# MkMacro Runtime Prompt

G19 owns `mkmacro-runtime-prompt`. Executing `MkAction::PromptInput` interpolates title, label and default, then submits a typed ID through `PromptBroker`. The launcher takes one current request and creates the scoped independent native prompt. The executor owns typed downstream variable and optional clipboard effects.

| Criterion | Source-backed behavior |
| --- | --- |
| MK-RUNTIME-PROMPT-01 | Show current title/prompt and focused single-line default. OK or accepted Enter sends literal text exactly once. Cancel, Escape, window close or app exit returns Cancelled and cleans the request/UI. |
| MK-RUNTIME-PROMPT-02 | Preserve one current slot, repaint and hidden-root bootstrap without moving or focusing the launcher. Handle stopped/disconnected runtime safely. Optional clipboard applies only through the executor's configured accepted response. |

Ordinary saved GPUI macros can run no-copy PromptInput through the owned playback and recorder pair. The GPUI child is topmost, retains its exact native mount and listens for request retirement after Stop. Paired Windows replay verified default focus, Enter, exact Unicode propagation, and OK with unchanged data. GPUI also verified Stop, Escape, Cancel and title Close after minimizing the root. True hidden-root replay, native failed-mount cleanup and clipboard-enabled GPUI prompts remain open. [Library and native evidence](../VALIDATION_LOG.md#g19-runtime-prompt-library-evidence)
