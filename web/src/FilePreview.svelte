<script lang="ts">
  import { Alert, Button, Checkbox, CodeBlock, Dialog, EmptyState, IconButton, Spinner } from "@cofob2/design-system-svelte";
  import { formatBytes } from "@cofob2/design-system-css";
  import { ChevronLeft, ChevronRight, Download } from "@lucide/svelte";
  import { base, imageType, type Entry, type Source } from "./files";
  let {
    source,
    list,
    entry = $bindable(),
    onsave,
    saving,
  }: {
    source: Source;
    /** Files for the previous and next buttons. */
    list: Entry[];
    entry?: Entry;
    onsave: (e: Entry) => void;
    saving: boolean;
  } = $props();

  type Content = { text?: string; picture?: string; truncated?: boolean; binary?: boolean; error?: string };
  let content = $state.raw<Content>();
  let attempt = $state(0);
  let wrap = $state(true);
  // The dialog keeps its content while it closes.
  let shown = $state.raw<Entry>();
  const at = $derived(list.findIndex((e) => e.path === entry?.path));
  const lines = $derived(content?.text === undefined ? 0 : content.text.split("\n").length);

  async function decode(e: Entry, blob: Blob, truncated: boolean): Promise<Content> {
    const type = imageType(e.name);
    if (type) return { picture: URL.createObjectURL(blob.slice(0, blob.size, type)) };
    const bytes = new Uint8Array(await blob.arrayBuffer());
    const wide = bytes[0] === 0xff && bytes[1] === 0xfe ? "utf-16le" : bytes[0] === 0xfe && bytes[1] === 0xff ? "utf-16be" : "";
    if (!wide && bytes.subarray(0, 8192).includes(0)) return { binary: true };
    // With `stream` a character that the limit cuts in half is left out.
    return { text: new TextDecoder(wide || "utf-8").decode(bytes, { stream: truncated }), truncated };
  }

  $effect(() => {
    void attempt;
    if (!entry) return;
    const current = entry;
    const abort = new AbortController();
    let picture: string | undefined;
    shown = current;
    content = undefined;
    source
      .read(current, abort.signal)
      .then(({ blob, truncated }) => decode(current, blob, truncated))
      .then((next) => {
        if (abort.signal.aborted) {
          if (next.picture) URL.revokeObjectURL(next.picture);
          return;
        }
        picture = next.picture;
        content = next;
      })
      .catch((e: Error) => {
        if (!abort.signal.aborted) content = { error: e.message };
      });
    return () => {
      abort.abort();
      if (picture) URL.revokeObjectURL(picture);
    };
  });

  function move(step: number) {
    entry = list[at + step] ?? entry;
  }
</script>

<Dialog
  size="lg"
  fullScreenOnMobile
  title={shown ? base(shown.name) : "Preview"}
  description={shown ? (shown.name.includes("/") ? shown.name + " · " : "") + formatBytes(shown.size) : undefined}
  open={!!entry}
  onOpenChange={(open) => {
    if (!open) entry = undefined;
  }}
  onkeydown={(e) => {
    if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
    if (e.target instanceof HTMLInputElement) return;
    if (e.key === "ArrowLeft") move(-1);
    if (e.key === "ArrowRight") move(1);
  }}
>
  <div class="content" aria-busy={!content}>
    {#if !content}<div class="center"><Spinner aria-label="Loading preview" /></div>
    {:else if content.error}
      <Alert tone="danger" title="Could not load the preview">{content.error}</Alert>
      <div><Button variant="secondary" onclick={() => attempt++}>Try again</Button></div>
    {:else if content.binary}
      <EmptyState title="No preview" description="This is a binary file. Download it to open it." />
    {:else if content.picture && shown}
      <div class="picture">
        <img
          src={content.picture}
          alt={base(shown.name)}
          onerror={() => (content = { error: "The browser cannot display this image." })}
        />
      </div>
    {:else if content.text === ""}
      <EmptyState title="Empty file" />
    {:else if content.text !== undefined}
      {#if content.truncated && shown}<Alert tone="warning"
          >You see the first 1 MiB of {formatBytes(shown.size)}. Download the file for the rest.</Alert
        >{/if}
      <Checkbox label="Wrap lines" bind:checked={wrap} />
      <div class={{ wrap }}><CodeBlock code={content.text} lineNumbers={lines <= 2000} aria-label="File content" /></div>
    {/if}
  </div>
  {#snippet footer()}
    <div class="foot">
      {#if list.length > 1 && at >= 0}
        <IconButton label="Previous file" disabled={at === 0} onclick={() => move(-1)}><ChevronLeft /></IconButton>
        <IconButton label="Next file" disabled={at === list.length - 1} onclick={() => move(1)}
          ><ChevronRight /></IconButton
        >
        <span class="position" role="status"
          ><span class="cf-visually-hidden">File </span>{at + 1} of {list.length}</span
        >
      {/if}
    </div>
    {#if shown}
      {const file = $derived(shown)}
      {#if source.href}<Button href={source.href(file)} download={base(file.name)}
          >{#snippet leading()}<Download size={16} />{/snippet}Download</Button
        >
      {:else}<Button loading={saving} onclick={() => onsave(file)}
          >{#snippet leading()}<Download size={16} />{/snippet}Download</Button
        >{/if}
    {/if}
  {/snippet}
</Dialog>

<style>
  .content {
    display: grid;
    gap: var(--cf-space-3);
    grid-template-columns: minmax(0, 1fr);
    min-block-size: 16rem;
    align-content: start;
  }
  .center {
    display: grid;
    place-items: center;
    min-block-size: 16rem;
  }
  .picture {
    display: grid;
    place-items: center;
    min-block-size: 16rem;
    padding: var(--cf-space-3);
    border-radius: var(--cf-radius-md);
    background: repeating-conic-gradient(var(--cf-color-surface-muted) 0 25%, var(--cf-color-canvas) 0 50%) 0 0 /
      1.25rem 1.25rem;
  }
  img {
    max-inline-size: 100%;
    max-block-size: 60dvh;
    object-fit: contain;
  }
  .wrap :global(pre),
  .wrap :global(code),
  .wrap :global(.cf-code-block__line) {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .foot {
    display: flex;
    align-items: center;
    gap: var(--cf-space-2);
    margin-inline-end: auto;
  }
  .position {
    color: var(--cf-color-text-muted);
    font-size: var(--cf-font-size-sm);
    font-variant-numeric: tabular-nums;
  }
</style>
