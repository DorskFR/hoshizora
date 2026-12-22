<script lang="ts">
let { code, html }: { code: string; html: string | null } = $props();
</script>

<!-- `html` comes from the highlighter, which escapes the source it is given. -->
<div class="code">
  {#if html}
    {@html html}
  {:else}
    <pre class="plain-code mono">{code}</pre>
  {/if}
</div>
