<script lang="ts">
import "@dorsk/tsumikit/styles/app.css";
import { passkeysSupported } from "@dorsk/kagi";
import { OwnerError, takeLinkToken } from "@dorsk/kagi/owner";
import { Button, Field, Input } from "@dorsk/tsumikit";
import { onMount } from "svelte";
import { owner, words } from "../../account/passkeys.svelte.ts";
import { m } from "../../paraglide/messages.js";

const token = takeLinkToken();

let step = $state<"checking" | "name" | "try" | "dead">("checking");
let name = $state("");
let busy = $state(false);
let error = $state("");

function failed(e: unknown) {
  const dead = step !== "try" && e instanceof OwnerError && e.reason === "refused";
  if (dead) step = "dead";
  error = dead ? m.passkeys_enrol_dead() : words(e);
}

onMount(() => {
  if (!passkeysSupported() || !token) {
    step = "dead";
    error = token ? m.passkeys_unsupported() : m.passkeys_enrol_empty();
    return;
  }
  owner.checkLink(token).then(() => {
    step = "name";
  }, failed);
});

async function run(action: () => Promise<void>, done: () => void) {
  busy = true;
  error = "";
  try {
    await action();
    done();
  } catch (e) {
    failed(e);
  } finally {
    busy = false;
  }
}

function add(event: SubmitEvent) {
  event.preventDefault();
  run(
    () => owner.enrol(token, name),
    () => {
      step = "try";
    },
  );
}

// Only here is the new passkey ever proven: everywhere else the certificate opens the page first.
async function signIn() {
  let used: string | undefined;
  await run(
    async () => {
      await owner.signIn();
      used = (await owner.status())?.passkeys.find((passkey) => passkey.current)?.name;
    },
    () => {
      if (used === name.trim()) location.replace("/");
      else error = m.passkeys_enrol_other();
    },
  );
}
</script>

<!-- A second link in the same tab changes only the fragment, which loads nothing by itself. -->
<svelte:window onhashchange={() => location.reload()} />

<main>
  <h1><img src="/favicon.svg" alt="" width="24" height="24" />hoshizora</h1>
  {#if step === 'checking'}
    {#if error}<p class="error" role="alert">{error}</p>{:else}<p role="status">{m.passkeys_enrol_checking()}</p>{/if}
  {:else if step === 'name'}
    <p>{m.passkeys_enrol_intro()}</p>
    <form onsubmit={add}>
      <Field label={m.passkeys_name()} hint={m.passkeys_name_hint()} for="passkey-name" {error}>
        <Input id="passkey-name" bind:value={name} maxlength={64} required autocomplete="off" />
      </Field>
      <Button type="submit" tone="accent" loading={busy}>{m.passkeys_add()}</Button>
    </form>
  {:else if step === 'try'}
    <p role="status">{m.passkeys_enrol_done()}</p>
    <Button tone="accent" loading={busy} onclick={signIn}>{m.passkeys_sign_in()}</Button>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  {:else}
    <p class="error" role="alert">{error}</p>
    <a href="/">{m.passkeys_enrol_open()}</a>
  {/if}
</main>

<style>
  main {
    display: grid;
    gap: var(--sp-4);
    max-width: 22rem;
    margin: 0 auto;
    padding: var(--sp-10) var(--sp-3);
  }
  h1 {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    margin: 0;
    font-size: var(--fs-lg);
  }
  p {
    margin: 0;
  }
  form {
    display: grid;
    gap: var(--sp-3);
  }
  .error {
    color: var(--danger);
  }
  a {
    color: var(--link);
  }
</style>
