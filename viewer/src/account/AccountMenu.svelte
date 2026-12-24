<script lang="ts">
import { Icon, Menu, type MenuItem } from "@dorsk/tsumikit";
import { onMount } from "svelte";
import { m } from "../paraglide/messages.js";
import Passkeys from "./Passkeys.svelte";
import { account, loadAccount, signIn, signOut } from "./passkeys.svelte.ts";

let open = $state(false);

onMount(loadAccount);

const items = $derived.by((): MenuItem[] =>
  account.status?.signedIn
    ? [
        {
          id: "passkeys",
          label: m.passkeys_title(),
          icon: "key-round",
          onselect: () => {
            open = true;
          },
        },
        { id: "sign-out", label: m.passkeys_sign_out(), icon: "log-out", onselect: signOut },
      ]
    : [{ id: "sign-in", label: m.passkeys_sign_in(), icon: "key-round", onselect: signIn }],
);
</script>

{#if account.status?.ready}
  <Menu label={m.passkeys_menu()} {items} placement="bottom-end" variant="ghost" size="sm">
    {#snippet trigger()}<Icon name="user" />{/snippet}
  </Menu>
{/if}
<Passkeys bind:open />
