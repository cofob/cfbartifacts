<script lang="ts">
  import { tick, untrack } from "svelte";
  import {
    Alert,
    Breadcrumbs,
    Button,
    Checkbox,
    IconButton,
    SearchField,
    Table,
    TableEmpty,
    TableSortHeader,
    Highlight,
    toast,
  } from "@cofob2/design-system-svelte";
  import { formatBytes, type TableSort } from "@cofob2/design-system-css";
  import { Download, Eye, File, FileArchive, FileImage, FileText, Folder, FolderOpen } from "@lucide/svelte";
  import { base, canPreview, imageType, isArchive, type Entry, type Source } from "./files";
  import { count, date, total } from "./format";
  import FilePreview from "./FilePreview.svelte";

  let {
    source,
    label,
    root,
    zip,
    dir,
    href,
    archiveHref,
    parents = [],
  }: {
    source: Source;
    label: string;
    /** Name of the top folder. */
    root: string;
    /** Name of a ZIP file, without the extension. */
    zip: string;
    dir: string;
    href: (dir: string) => string;
    /** Link that opens a .tar.zst file as a folder. */
    archiveHref?: (path: string) => string;
    parents?: { label: string; href: string }[];
  } = $props();

  type Item = { key: string; text: string; folder: boolean; files: Entry[]; size: number };
  const PAGE = 200;
  let filter = $state("");
  let sort = $state<TableSort | null>({ column: "name", direction: "ascending" });
  let picked = $state.raw(new Set<string>());
  let limit = $state(PAGE);
  let open = $state.raw<Entry>();
  let received = $state(0);
  let job = $state.raw<AbortController>();
  let box: HTMLElement;
  let last = -1;
  let shift = false;

  const prefix = $derived(dir ? dir + "/" : "");
  const needle = $derived(filter.trim().toLowerCase());
  const inside = $derived(prefix ? source.entries.filter((e) => e.name.startsWith(prefix)) : source.entries);
  const dated = $derived(source.entries.some((e) => e.modified));
  const columns = $derived(3 + Number(dated) + Number(!source.readonly));
  const items = $derived.by(() => {
    const folders = new Map<string, Item>();
    const files: Item[] = [];
    for (const e of inside) {
      const rest = e.name.slice(prefix.length);
      const cut = rest.indexOf("/");
      if (needle || cut < 0) {
        if (!needle || rest.toLowerCase().includes(needle))
          files.push({ key: "f:" + e.path, text: rest, folder: false, files: [e], size: e.size });
        continue;
      }
      const text = rest.slice(0, cut);
      let item = folders.get(text);
      if (!item) folders.set(text, (item = { key: "d:" + text, text, folder: true, files: [], size: 0 }));
      item.files.push(e);
      item.size += e.size;
    }
    const sign = sort?.direction === "descending" ? -1 : 1;
    const names = new Intl.Collator("en", { numeric: true, sensitivity: "base" });
    const compare = (a: Item, b: Item) =>
      sign *
      ((sort?.column === "size"
        ? a.size - b.size
        : sort?.column === "modified"
          ? (a.files[0]!.modified || "").localeCompare(b.files[0]!.modified || "")
          : 0) || names.compare(a.text, b.text));
    return [...[...folders.values()].sort(compare), ...files.sort(compare)];
  });
  const chosen = $derived(source.entries.filter((e) => picked.has(e.path)));
  const all = $derived(items.flatMap((i) => i.files));
  const marked = $derived(all.filter((e) => picked.has(e.path)).length);
  const previews = $derived(items.filter((i) => !i.folder && canPreview(i.files[0]!)).map((i) => i.files[0]!));
  const crumbs = $derived([
    ...parents,
    { label: root, href: href("") },
    ...(dir ? dir.split("/").map((text, i, parts) => ({ label: text, href: href(parts.slice(0, i + 1).join("/")) })) : []),
  ]);

  // The link that opened the folder is gone, so the focus moves to the new list.
  let before = untrack(() => dir);
  $effect(() => {
    if (dir === before) return;
    before = dir;
    filter = "";
    limit = PAGE;
    last = -1;
    void tick().then(() => box.focus({ preventScroll: true }));
  });
  $effect(() => () => job?.abort());

  function mark(files: Entry[], on: boolean) {
    const next = new Set(picked);
    for (const e of files) {
      if (on) next.add(e.path);
      else next.delete(e.path);
    }
    picked = next;
  }
  function toggle(at: number, on: boolean) {
    const from = shift && last >= 0 ? Math.min(last, at) : at;
    const to = shift && last >= 0 ? Math.max(last, at) : at;
    mark(
      items.slice(from, to + 1).flatMap((i) => i.files),
      on,
    );
    last = at;
  }
  async function save(files: Entry[]) {
    if (job) return;
    const current = (job = new AbortController());
    received = 0;
    try {
      const folder = dir ? "-" + base(dir) : "";
      await source.save(files, zip + folder + ".zip", (n) => (received = n), current.signal);
    } catch (e) {
      if (!current.signal.aborted) toast("Download failed: " + (e as Error).message, { tone: "danger" });
    } finally {
      job = undefined;
    }
  }
</script>

<section class="browser" aria-label={label} tabindex="-1" bind:this={box}>
  <div class="bar">
    <div class="crumbs"><Breadcrumbs label="Folder" items={crumbs} /></div>
    <div class="filter">
      <SearchField
        aria-label="Filter files"
        placeholder={dir ? "Filter in " + base(dir) : "Filter files"}
        size="sm"
        bind:value={filter}
        onValueChange={() => {
          limit = PAGE;
          last = -1;
        }}
      />
    </div>
  </div>

  <Table {label} minWidth="0" headerTone="muted" striped={false} verticalAlign="middle" bind:sort onSortChange={() => (last = -1)}>
    <thead>
      <tr>
        {#if !source.readonly}<th scope="col"
            ><Checkbox
              class="cf-table-checkbox"
              aria-label="Select all files in this list"
              disabled={!all.length}
              checked={marked > 0 && marked === all.length}
              indeterminate={marked > 0 && marked < all.length}
              onchange={(e) => mark(all, e.currentTarget.checked)}
            /></th
          >{/if}
        <TableSortHeader column="name">Name</TableSortHeader>
        {#if dated}<TableSortHeader column="modified" class="wide">Modified</TableSortHeader>{/if}
        <TableSortHeader column="size" class="wide" data-numeric>Size</TableSortHeader>
        <th scope="col"><span class="cf-visually-hidden">Actions</span></th>
      </tr>
    </thead>
    {#if !items.length}
      <TableEmpty {columns}
        >{needle ? "No files match “" + filter.trim() + "”." : dir ? "This folder is empty." : "No files."}</TableEmpty
      >
    {:else}
      <tbody>
        {#each items.slice(0, limit) as item, at (item.key)}
          {const file = $derived(item.files[0]!)}
          {const on = $derived(item.files.filter((e) => picked.has(e.path)).length)}
          {const archive = $derived(!item.folder && archiveHref && isArchive(file.name))}
          <tr>
            {#if !source.readonly}<td
                ><Checkbox
                  class="cf-table-checkbox"
                  aria-label={"Select " + item.text}
                  checked={on === item.files.length}
                  indeterminate={on > 0 && on < item.files.length}
                  onclick={(e) => (shift = e.shiftKey)}
                  onchange={(e) => toggle(at, e.currentTarget.checked)}
                /></td
              >{/if}
            <td class="name">
              <div class="entry">
                <span class="icon" data-folder={item.folder || archive || undefined} aria-hidden="true">
                  {#if item.folder}<Folder size={18} />
                  {:else if isArchive(file.name)}<FileArchive size={18} />
                  {:else if imageType(file.name)}<FileImage size={18} />
                  {:else if canPreview(file)}<FileText size={18} />
                  {:else}<File size={18} />{/if}
                </span>
                <div>
                  {#if item.folder}<a class="open" href={href(prefix + item.text)}>{item.text}</a>
                  {:else if archive}<a class="open" href={archiveHref!(file.path)}
                      ><Highlight text={item.text} query={needle} /></a
                    >
                  {:else if !source.readonly && canPreview(file)}<button
                      class="open"
                      type="button"
                      onclick={() => (open = file)}><Highlight text={item.text} query={needle} /></button
                    >
                  {:else}<Highlight text={item.text} query={needle} />{/if}
                  <span class="meta"
                    >{#if item.folder}{count(item.files.length, "file")}{/if}<span class="narrow"
                      >{item.folder ? " · " : ""}{formatBytes(item.size)}</span
                    ></span
                  >
                </div>
              </div>
            </td>
            {#if dated}<td class="wide muted">{item.folder ? "" : date(file.modified)}</td>{/if}
            <td class="wide muted" data-numeric>{formatBytes(item.size)}</td>
            <td class="actions">
              <div>
                {#if archive}<span class="wide"
                    ><IconButton variant="ghost" size="sm" label={"Browse " + item.text} href={archiveHref!(file.path)}
                      ><FolderOpen /></IconButton
                    ></span
                  >
                {:else if !item.folder && !source.readonly && canPreview(file)}<span class="wide"
                    ><IconButton variant="ghost" size="sm" label={"Preview " + item.text} onclick={() => (open = file)}
                      ><Eye /></IconButton
                    ></span
                  >{/if}
                {#if source.readonly}<!-- Names only -->
                {:else if !item.folder && source.href}<IconButton
                    variant="ghost"
                    size="sm"
                    label={"Download " + item.text}
                    href={source.href(file)}
                    download={base(file.name)}><Download /></IconButton
                  >
                {:else}<IconButton
                    variant="ghost"
                    size="sm"
                    label={"Download " + item.text}
                    title={item.files.length > source.limit
                      ? "Too many files for one download"
                      : "Download " + item.text}
                    disabled={!!job || item.files.length > source.limit}
                    onclick={() => save(item.files)}><Download /></IconButton
                  >{/if}
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    {/if}
  </Table>

  {#if items.length > limit}<div class="more">
      <Button variant="secondary" size="sm" onclick={() => (limit += PAGE * 5)}
        >Show more ({(items.length - limit).toLocaleString("en")} left)</Button
      >
    </div>{/if}

  {#if chosen.length > source.limit && !source.readonly}<Alert tone="warning"
      >One download can have up to {source.limit.toLocaleString("en")} files. Select fewer files, or download the whole
      archive.</Alert
    >{/if}
  <div class="status" data-active={chosen.length || job ? true : undefined}>
    <span role="status">
      {#if job}{received ? formatBytes(received) + " received" : "Preparing the download…"}
      {:else if chosen.length}{count(chosen.length, "file")} selected · {formatBytes(total(chosen))}
      {:else}{count(needle ? items.length : inside.length, "file")} · {formatBytes(total(needle ? all : inside))}{/if}
    </span>
    <div class="buttons">
      {#if job}<Button variant="secondary" size="sm" onclick={() => job?.abort()}>Cancel</Button>
      {:else if chosen.length}
        <Button variant="ghost" size="sm" onclick={() => (picked = new Set())}>Clear</Button>
        <Button size="sm" disabled={chosen.length > source.limit} onclick={() => save(chosen)}
          >{#snippet leading()}<Download size={16} />{/snippet}Download selected</Button
        >
      {/if}
    </div>
  </div>
</section>

<FilePreview {source} list={previews} bind:entry={open} saving={!!job} onsave={(e) => save([e])} />

<style>
  .browser {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--cf-space-3);
  }
  .browser:focus {
    outline: none;
  }
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--cf-space-2) var(--cf-space-4);
  }
  .crumbs {
    flex: 1 1 16rem;
    min-inline-size: 0;
  }
  .filter {
    flex: 0 1 18rem;
  }
  .browser :global(.cf-table-checkbox .cf-checkbox__content) {
    display: none;
  }
  .browser :global(tbody tr:hover) {
    background: var(--cf-color-surface-muted);
  }
  .name {
    overflow-wrap: anywhere;
  }
  .entry {
    display: flex;
    gap: var(--cf-space-3);
    align-items: center;
  }
  .icon {
    display: inline-flex;
    flex: none;
    color: var(--cf-color-text-subtle);
  }
  .icon[data-folder] {
    color: var(--cf-color-accent);
  }
  .open {
    padding: 0;
    border: 0;
    background: none;
    color: var(--cf-color-text-strong);
    font: inherit;
    font-weight: var(--cf-font-weight-medium);
    text-align: start;
    text-decoration: none;
    cursor: pointer;
    overflow-wrap: anywhere;
  }
  .open:hover {
    color: var(--cf-color-accent);
    text-decoration: underline;
  }
  .open:focus-visible {
    border-radius: var(--cf-radius-xs);
    outline: 2px solid var(--cf-color-focus);
    outline-offset: 2px;
  }
  .meta {
    display: block;
    color: var(--cf-color-text-muted);
    font-size: var(--cf-font-size-xs);
  }
  .muted {
    color: var(--cf-color-text-muted);
    white-space: nowrap;
  }
  .narrow {
    display: none;
  }
  .actions {
    inline-size: 1px;
  }
  .actions div {
    display: flex;
    justify-content: flex-end;
    gap: var(--cf-space-1);
  }
  .more {
    text-align: center;
  }
  .status {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--cf-space-2);
    min-block-size: 2.5rem;
    color: var(--cf-color-text-muted);
    font-size: var(--cf-font-size-sm);
  }
  .status[data-active] {
    position: sticky;
    inset-block-end: var(--cf-space-3);
    z-index: var(--cf-z-sticky);
    padding: var(--cf-space-2) var(--cf-space-3);
    border: 1px solid var(--cf-color-border-strong);
    border-radius: var(--cf-radius-lg);
    background: var(--cf-color-surface-raised);
    box-shadow: var(--cf-shadow-md);
    color: var(--cf-color-text-strong);
  }
  .buttons {
    display: flex;
    white-space: nowrap;
    gap: var(--cf-space-2);
  }
  @media (width < 40rem) {
    .filter {
      flex: 1 1 100%;
    }
    .browser :global(.wide) {
      display: none;
    }
    .narrow {
      display: inline;
    }
  }
</style>
