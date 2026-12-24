import { OwnerError, type OwnerFailure, type OwnerStatus, ownerClient } from "@dorsk/kagi/owner";
import { toasts } from "@dorsk/tsumikit";
import { m } from "../paraglide/messages.js";

export const owner = ownerClient();

/** `status` stays null while the server has passkeys turned off. */
export const account = $state<{ status: OwnerStatus | null }>({ status: null });

export async function loadAccount(): Promise<void> {
  account.status = await owner.status();
}

const WORDS: Record<Exclude<OwnerFailure, "step_up">, () => string> = {
  cancelled: m.passkeys_error_cancelled,
  refused: m.passkeys_error_refused,
  name_taken: m.passkeys_error_name_taken,
  already_added: m.passkeys_error_already_added,
  full: m.passkeys_error_full,
  too_many: m.passkeys_error_too_many,
  invalid: m.passkeys_error_invalid,
  offline: m.passkeys_error_offline,
  failed: m.passkeys_error_failed,
};

export function words(error: unknown): string {
  const reason = error instanceof OwnerError ? error.reason : "failed";
  return WORDS[reason === "step_up" ? "refused" : reason]();
}

export async function signIn(): Promise<void> {
  try {
    await owner.signIn();
    toasts.ok(m.passkeys_signed_in());
  } catch (error) {
    toasts.error(words(error));
  }
  await loadAccount();
}

export async function signOut(): Promise<void> {
  try {
    await owner.signOut();
    toasts.ok(m.passkeys_signed_out());
  } catch (error) {
    toasts.error(words(error));
  }
  await loadAccount();
}
