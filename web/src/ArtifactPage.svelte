<script lang="ts">
  import {
    Alert,
    Badge,
    Button,
    CodeBlock,
    CopyButton,
    DescriptionList,
    EmptyState,
    Inline,
    Link,
    Select,
    Skeleton,
    Stack,
    Table,
    Tabs,
    Text,
  } from "@cofob2/design-system-svelte";
  import { formatBytes } from "@cofob2/design-system-css";
  import { Download } from "@lucide/svelte";
  import type { Row } from "./api";
  import { base, isArchive, listed, packed, stored, type Source } from "./files";
  import { count, date, fields, pretty, total } from "./format";
  import FileBrowser from "./FileBrowser.svelte";

  let { info, versions, onshare }: { info: Row; versions: Row[]; onshare: (version: Row) => void } = $props();

  type View = { version: string; archive: string; dir: string };
  const read = (search: string): View => {
    const p = new URLSearchParams(search);
    return { version: p.get("version") || "", archive: p.get("archive") || "", dir: p.get("dir") || "" };
  };
  const href = (v: View) => {
    const p = new URLSearchParams({ artifact: info.id });
    for (const [k, x] of Object.entries(v)) if (x) p.set(k, x);
    return "/artifacts?" + p;
  };
  let view = $state.raw(read(location.search));
  let tab = $state("files");
  let attempt = $state(0);
  let packedFiles = $state.raw<{ source?: Source; error?: string }>({});
  const ver = $derived(versions.find((v) => v.id === view.version) ?? versions[0]);
  const native = $derived(!!ver?.storage.startsWith("tar-"));
  const external = $derived(ver?.storage === "fileless");
  const physical = $derived(ver && stored(info.id, ver));
  const parent = $derived(versions.find((v) => v.id === ver?.parent));
  const raw = $derived(
    physical?.entries.find((e) => (native ? isArchive(e.path) : !!view.archive && e.path === view.archive)),
  );
  const zip = $derived(
    view.archive ? base(view.archive).replace(/\.(tar\.zst|tzst)$/i, "") : info.id.split("/")[1] + "-v" + ver?.number,
  );
  // Strings, so that the archive loads again only when one of them changes.
  const archive = $derived(native ? "" : view.archive);
  const versionId = $derived(ver?.id || "");
  const inArchive = $derived(!external && (native || !!archive));

  $effect(() => {
    void attempt;
    packedFiles = {};
    if (!inArchive) return;
    let current = true;
    packed(info.id, versionId, archive).then(
      (source) => current && (packedFiles = { source }),
      (e: Error) => current && (packedFiles = { error: e.message }),
    );
    return () => (current = false);
  });

  function go(next: View) {
    history.pushState(null, "", href(next));
    view = next;
  }
  /** Opens links to this artifact without a page load. */
  function links(node: HTMLElement) {
    const click = (e: MouseEvent) => {
      const a = (e.target as Element).closest("a");
      if (!a || a.hasAttribute("download") || e.defaultPrevented || e.button) return;
      if (e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
      const to = new URL(a.href);
      if (to.origin !== location.origin || to.pathname !== "/artifacts") return;
      if (to.searchParams.get("artifact") !== info.id) return;
      e.preventDefault();
      go(read(to.search));
      tab = "files";
    };
    node.addEventListener("click", click);
    return () => node.removeEventListener("click", click);
  }
</script>

<svelte:window onpopstate={() => (view = read(location.search))} />

{#if !ver}
  <EmptyState title="No versions" description="Upload files to create the first version." />
{:else}
  {#snippet files()}
    <Stack>
      {#if ver.storage === "tar-zst-incremental"}<Alert
          >Browse the full snapshot below. The incremental archive contains only changes since
          {#if parent}<Link href={href({ version: parent.id, archive: "", dir: "" })}>version {parent.number}</Link
            >{:else}its parent version{/if}.</Alert
        >{/if}
      {#if external}
        <Inline>
          <strong>Storage location</strong>
          <CopyButton value={ver.meta.storage} copyLabel="Copy location" />
        </Inline>
        <div class="location">{ver.meta.storage}</div>
        <Text tone="muted">Only the metadata is stored here. Access to the files is managed separately.</Text>
      {:else if !inArchive}
        {#key versionId}<FileBrowser
            source={physical!}
            label="Version files"
            root="Files"
            {zip}
            dir={view.dir}
            href={(dir) => href({ version: versionId, archive: "", dir })}
            archiveHref={(path) => href({ version: versionId, archive: path, dir: "" })}
          />{/key}
      {:else}
        {#if packedFiles.error}
          <Alert tone="danger" title="Could not read the archive">{packedFiles.error}</Alert>
          <Inline
            ><Button variant="secondary" onclick={() => attempt++}>Try again</Button>
            {#if !native}<Link href={href({ version: versionId, archive: "", dir: "" })}>Back to files</Link>{/if}
          </Inline>
        {/if}
        {#if packedFiles.source || (packedFiles.error && native && ver.entries?.length)}
          {#key packedFiles}<FileBrowser
              source={packedFiles.source || listed(ver)}
              label="Archive contents"
              root={native ? "Archive" : base(archive)}
              {zip}
              dir={view.dir}
              parents={native ? [] : [{ label: "Files", href: href({ version: versionId, archive: "", dir: "" }) }]}
              href={(dir) => href({ version: versionId, archive, dir })}
            />{/key}
        {:else if !packedFiles.error}
          <div class="loading" role="status">
            <Text tone="muted">Reading the archive. A large one can take some time.</Text>
            {#each [70, 45, 60, 35, 50] as width}<Skeleton width={width + "%"} height="1.5rem" />{/each}
          </div>
        {/if}
      {/if}
    </Stack>
  {/snippet}
  {#snippet objects()}<FileBrowser
      source={physical!}
      label="Stored files"
      root="Stored files"
      {zip}
      dir=""
      href={() => href({ version: versionId, archive: "", dir: "" })}
    />{/snippet}
  {#snippet history_()}
    <Table label="Versions" minWidth="0" headerTone="muted" striped={false}>
      <thead
        ><tr
          ><th scope="col">Version</th><th scope="col">Created</th><th scope="col" class="wide">Storage</th><th
            scope="col"
            class="wide"
            data-numeric>Files</th
          ><th scope="col" data-numeric>Size</th></tr
        ></thead
      >
      <tbody>
        {#each versions as v, i (v.id)}
          <tr aria-current={v === ver ? "true" : undefined}>
            <td
              ><Inline
                ><Link href={href({ version: v.id, archive: "", dir: "" })}>v{v.number}</Link>{#if !i}<Badge size="sm"
                    >Latest</Badge
                  >{/if}</Inline
              ></td
            >
            <td>{date(v.completed)}</td>
            <td class="wide">{v.storage}</td>
            <td class="wide" data-numeric>{(v.entries?.length || v.files.length).toLocaleString("en")}</td>
            <td data-numeric>{v.storage === "fileless" ? "External" : formatBytes(total(v.files))}</td>
          </tr>
        {/each}
      </tbody>
    </Table>
  {/snippet}
  {#snippet details()}<DescriptionList
      layout="side-by-side"
      divided
      items={fields({
        version: ver.id,
        ...ver.meta,
        connector: ver.connector,
        submitted: ver.submitted,
        completed: ver.completed,
        parent: ver.parent,
        restore: ver.restore,
      })}
    />{/snippet}
  {#snippet manifest()}<CodeBlock code={pretty(ver)} language="json" />{/snippet}

  <div class="page" {@attach links}>
    <div class="version">
      <div class="pick">
        <Select
          label="Version"
          options={versions.map((v, i) => ({
            label: "v" + v.number + " · " + date(v.completed) + (i ? "" : " · latest"),
            value: v.id,
          }))}
          bind:value={() => versionId, (id) => go({ version: id || "", archive: "", dir: "" })}
        />
      </div>
      <Inline>
        <Badge>{ver.storage}</Badge>
        {#if ver.meta?.encryption}<Badge tone="info">Encrypted</Badge>{/if}
        {#if external}<Text as="span" tone="muted" size="sm">Stored externally</Text>
        {:else}<Text as="span" tone="muted" size="sm"
          >{count(ver.files.length, native ? "object" : "file")} · {formatBytes(total(ver.files))} stored</Text
        >{/if}
      </Inline>
      {#if !external}<div class="buttons">
        {#if raw && physical}<Button
            variant="secondary"
            href={physical.href!(raw)}
            download={base(raw.name)}>{#snippet leading()}<Download size={16} />{/snippet}{ver.storage === "tar-zst-incremental" ? "Download changes" : "Download archive"}</Button
          >{/if}
        <Button
          variant="secondary"
          disabled={ver.storage === "tar-zst-incremental"}
          title={ver.storage === "tar-zst-incremental" ? "Incremental versions cannot be shared" : undefined}
          onclick={() => onshare(ver)}>Share</Button
        >
      </div>{/if}
    </div>
    <Tabs
      label="Version"
      scrollable
      bind:value={tab}
      tabs={[
        { id: "files", label: external ? "Location" : native ? "Contents" : "Files", content: files },
        ...(native ? [{ id: "objects", label: "Stored files", content: objects }] : []),
        { id: "versions", label: "Versions (" + versions.length + ")", content: history_ },
        { id: "details", label: "Details", content: details },
        { id: "manifest", label: "Manifest", content: manifest },
      ]}
    />
  </div>
{/if}

<style>
  .location {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .page {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--cf-space-5);
  }
  .version {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: var(--cf-space-3) var(--cf-space-4);
  }
  .version > :global(.cf-inline) {
    min-block-size: 2.5rem;
  }
  .pick {
    flex: 0 1 20rem;
    min-inline-size: 0;
  }
  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: var(--cf-space-2);
    margin-inline-start: auto;
  }
  .loading {
    display: grid;
    gap: var(--cf-space-3);
    padding-block: var(--cf-space-3);
  }
  @media (width < 40rem) {
    .pick {
      flex-basis: 100%;
    }
    .buttons {
      margin-inline-start: 0;
    }
    .wide {
      display: none;
    }
  }
</style>
