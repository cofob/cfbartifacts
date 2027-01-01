<script lang="ts">
  import {
    Badge,
    IconButton,
    Link,
    RelativeTime,
    Table,
    TableCheckbox,
    TableSelection,
    TableSortHeader,
    Tag,
  } from "@cofob2/design-system-svelte";
  import { formatBytes, type TableSort } from "@cofob2/design-system-css";
  import { Pencil } from "@lucide/svelte";
  import type { Row } from "./api";
  import { artifactUrl, count, zone } from "./format";

  let {
    rows,
    limit = Infinity,
    selectable = false,
    checked = $bindable([]),
    sort = $bindable(null),
    onedit,
  }: {
    rows: Row[];
    limit?: number;
    selectable?: boolean;
    checked?: readonly string[];
    sort?: TableSort | null;
    onedit?: (project: Row) => void;
  } = $props();

  const when = (r: Row) => r.updated || r.completed || r.created;
  const projects = $derived(rows.length > 0 && rows.every((r) => r.kind === "project"));
  const sorted = $derived.by(() => {
    const sign = sort?.direction === "descending" ? -1 : 1;
    const by = sort?.column;
    return [...rows]
      .sort(
        (a, b) =>
          sign *
          (by === "size"
            ? (a.size || 0) - (b.size || 0)
            : by === "name"
              ? (a.meta?.title || a.id).localeCompare(b.meta?.title || b.id)
              : (when(a) || "").localeCompare(when(b) || "")),
      )
      .slice(0, limit);
  });
  const ids = $derived(sorted.filter((r) => r.kind === "artifact").map((r) => r.id as string));
</script>

{#snippet time(r: Row)}{#if when(r)}<RelativeTime value={when(r)} timeZone={zone} />{:else}—{/if}{/snippet}

<div class="catalog">
  <TableSelection rows={ids} bind:value={checked} selectedLabel="Artifacts selected">
    <Table label="Catalog" minWidth="0" headerTone="muted" striped={false} bind:sort>
      <thead>
        <tr>
          {#if selectable}<th scope="col"><TableCheckbox label="Select all artifacts" /></th>{/if}
          <TableSortHeader column="name">Name</TableSortHeader>
          {#if projects}<th scope="col" class="wide" data-numeric>Artifacts</th>
          {:else}
            <th scope="col" class="wide">Project</th>
            <th scope="col" class="wide" data-numeric>Version</th>
            <TableSortHeader column="size" class="wide" data-numeric>Size</TableSortHeader>
          {/if}
          <TableSortHeader column="updated" class="wide">{projects ? "Created" : "Updated"}</TableSortHeader>
          {#if onedit}<th scope="col"><span class="cf-visually-hidden">Actions</span></th>{/if}
        </tr>
      </thead>
      <tbody>
        {#each sorted as row (row.kind + row.id + (row.artifact || ""))}
          <tr>
            {#if selectable}<td
                >{#if row.kind === "artifact"}<TableCheckbox label={"Select " + row.id} value={row.id} />{/if}</td
              >{/if}
            <td class="name">
              <div class="title">
                <Link
                  quiet
                  href={row.kind === "project"
                    ? "/artifacts?project=" + encodeURIComponent(row.id)
                    : row.kind === "version"
                      ? artifactUrl(row.artifact) + "&version=" + encodeURIComponent(row.id)
                      : artifactUrl(row.artifact || row.id)}>{row.meta?.title || row.id}</Link
                >
                {#if row.archived}<Badge size="sm">Archived</Badge>{/if}
                {#if row.storage === "fileless"}<Badge size="sm">External</Badge>{/if}
              </div>
              <span class="meta">{row.kind === "version" ? row.artifact : row.id}</span>
              {#if row.meta?.description && projects}<span class="description">{row.meta.description}</span>{/if}
              {#if row.meta?.tags?.length}<div class="tags">
                  {#each row.meta.tags.slice(0, 4) as tag}<Tag size="sm">{tag}</Tag>{/each}
                  {#if row.meta.tags.length > 4}<span class="meta">+{row.meta.tags.length - 4}</span>{/if}
                </div>{/if}
              <span class="meta narrow"
                >{#if row.count != null}{count(row.count, "artifact")} ·
                {/if}{#if row.number || row.latest}v{row.number || row.latest} ·
                {/if}{#if row.size != null}{formatBytes(row.size)} ·
                {/if}{@render time(row)}</span
              >
            </td>
            {#if projects}<td class="wide" data-numeric>{row.count ?? "—"}</td>
            {:else}
              <td class="wide"
                ><Link quiet href={"/artifacts?project=" + encodeURIComponent(row.project)}>{row.project}</Link></td
              >
              <td class="wide" data-numeric>{row.number || row.latest ? "v" + (row.number || row.latest) : "—"}</td>
              <td class="wide" data-numeric>{row.size != null ? formatBytes(row.size) : "—"}</td>
            {/if}
            <td class="wide muted">{@render time(row)}</td>
            {#if onedit}<td class="actions"
                ><IconButton variant="ghost" size="sm" label={"Edit " + row.id} onclick={() => onedit(row)}
                  ><Pencil /></IconButton
                ></td
              >{/if}
          </tr>
        {/each}
      </tbody>
    </Table>
  </TableSelection>
</div>

<style>
  .catalog :global(tbody tr:hover) {
    background: var(--cf-color-surface-muted);
  }
  .name {
    overflow-wrap: anywhere;
  }
  .title,
  .tags {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--cf-space-1) var(--cf-space-2);
  }
  .title {
    font-weight: var(--cf-font-weight-semibold);
  }
  .tags {
    margin-block-start: var(--cf-space-1);
  }
  .meta,
  .description {
    display: block;
    color: var(--cf-color-text-muted);
    font-size: var(--cf-font-size-xs);
  }
  .description {
    max-inline-size: 42rem;
    font-size: var(--cf-font-size-sm);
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
  @media (width < 48rem) {
    .catalog :global(.wide) {
      display: none;
    }
    .narrow {
      display: block;
    }
  }
</style>
