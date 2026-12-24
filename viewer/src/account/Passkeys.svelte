<script lang="ts">
import { passkeysSupported, type StepUp, stepUpReason } from "@dorsk/kagi";
import { OwnerError, type OwnerPasskey } from "@dorsk/kagi/owner";
import {
  Button,
  Callout,
  ConfirmModal,
  Field,
  IconButton,
  Input,
  Modal,
  Timestamp,
} from "@dorsk/tsumikit";
import { m } from "../paraglide/messages.js";
import { account, loadAccount, owner, words } from "./passkeys.svelte.ts";

let { open = $bindable(false) }: { open?: boolean } = $props();

let name = $state("");
let busy = $state(false);
let error = $state("");
let old = $state<StepUp | null>(null);
let removing = $state<OwnerPasskey | null>(null);

const passkeys = $derived(account.status?.passkeys ?? []);

/** Runs one change. A sign-in that is too old asks for a new one first. */
async function run(change: () => Promise<void>) {
  busy = true;
  error = "";
  try {
    await change();
    old = null;
  } catch (e) {
    if (e instanceof OwnerError && e.stepUp) old = e.stepUp;
    else error = words(e);
  } finally {
    busy = false;
    await loadAccount();
    if (!account.status?.signedIn) open = false;
  }
}

function add(event: SubmitEvent) {
  event.preventDefault();
  run(async () => {
    await owner.add(name);
    name = "";
  });
}

async function remove() {
  const id = removing?.id;
  removing = null;
  if (id !== undefined) await run(() => owner.remove(id));
}
</script>

<Modal bind:open title={m.passkeys_title()} size="sm">
  {#snippet body()}
    <ul>
      {#each passkeys as passkey (passkey.id)}
        <li>
          <span class="name">{passkey.name}</span>
          <small>
            {#if passkey.current}
              {m.passkeys_this()}
            {:else if passkey.lastUsedAt}
              {m.passkeys_last_used()}
              <Timestamp value={passkey.lastUsedAt * 1000} mode="relative" details={false} />
            {:else}
              {m.passkeys_never_used()}
            {/if}
          </small>
          <IconButton
            icon="trash"
            label={m.passkeys_remove({ name: passkey.name })}
            variant="ghost"
            disabled={busy}
            onclick={() => {
              removing = passkey;
            }}
          />
        </li>
      {/each}
    </ul>
    {#if old}
      <Callout tone="warn" title={stepUpReason(old)}>
        {m.passkeys_again_note()}
        {#snippet actions()}
          <Button size="sm" loading={busy} onclick={() => run(() => owner.signIn())}>
            {m.passkeys_again()}
          </Button>
        {/snippet}
      </Callout>
    {:else if passkeysSupported()}
      <form onsubmit={add}>
        <Field label={m.passkeys_name()} hint={m.passkeys_name_hint()} for="passkey-name" {error}>
          <Input id="passkey-name" bind:value={name} maxlength={64} required autocomplete="off" />
        </Field>
        <Button type="submit" loading={busy}>{m.passkeys_add()}</Button>
      </form>
    {/if}
  {/snippet}
</Modal>

<ConfirmModal
  open={removing !== null}
  title={m.passkeys_remove_title({ name: removing?.name ?? '' })}
  message={m.passkeys_remove_note()}
  confirmLabel={m.passkeys_remove_confirm()}
  tone="danger"
  onconfirm={remove}
  oncancel={() => {
    removing = null;
  }}
/>

<style>
  ul {
    list-style: none;
    margin: 0 0 var(--sp-4);
    padding: 0;
  }
  li {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-height: var(--touch-target);
    border-bottom: 1px solid var(--c-border);
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  small {
    color: var(--text-muted);
  }
  form {
    display: grid;
    gap: var(--sp-3);
  }
</style>
