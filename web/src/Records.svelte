<script lang="ts">
  import {
    Badge,
    Button,
    Card,
    CodeBlock,
    Disclosure,
    EmptyState,
    Heading,
    Inline,
    Link,
    Progress,
    Stack,
    Text,
  } from "@cofob2/design-system-svelte";
  import { formatBytes } from "@cofob2/design-system-css";
  import { api, type Row } from "./api";
  import { artifactUrl, count, date, pretty, total } from "./format";

  let {
    page,
    rows,
    me,
    busy,
    change,
    confirm,
    edit,
    run,
  }: {
    page: string;
    rows: Row[];
    me: Row;
    busy: boolean;
    change: (op: string, v: Row) => void;
    confirm: (q: { title: string; description: string; label: string; op: string; value: Row }) => void;
    edit: (name: string, data: Row) => void;
    run: (fn: () => Promise<void>) => void;
  } = $props();

  let limit = $state(30);
  const now = Date.now();
  const live = (r: Row) =>
    page === "approvals"
      ? r.status === "pending" && r.expires * 1000 > now
      : page === "transfers"
        ? ["pending", "uploading"].includes(r.status)
        : !r.revoked && !(r.expires && r.expires * 1000 <= now);
  const current = $derived(rows.filter(live));
  const past = $derived(rows.filter((r) => !live(r)));
  const names: Row = {
    approvals: ["Waiting for you", "History", "No downloads wait for approval"],
    transfers: ["In progress", "History", "No transfers in progress"],
    shares: ["Public links", "Revoked and expired", "No public links"],
    connections: ["Connected", "Revoked and expired", "No connections"],
  };
  const words = $derived((names[page] || ["Items", "History", "No items"]) as string[]);
  const sent = (r: Row) =>
    r.files.reduce(
      (n: number, f: Row) =>
        n + (f.done ? f.size : Math.min(f.size, Object.keys(f.parts || {}).length * f.part_size)),
      0,
    );
  function status(r: Row): { text: string; tone: "neutral" | "success" | "warning" | "danger" | "info" } {
    if (r.revoked) return { text: "Revoked", tone: "neutral" };
    if (page === "shares")
      return r.active
        ? { text: "Active", tone: "success" }
        : live(r)
          ? { text: "Paused", tone: "warning" }
          : { text: "Expired", tone: "neutral" };
    if (page === "connections") return { text: r.kind, tone: "info" };
    if (page === "approvals" && r.status === "pending" && !live(r)) return { text: "Expired", tone: "neutral" };
    const tones: Record<string, "success" | "warning" | "danger" | "info"> = {
      pending: "warning",
      uploading: "info",
      approved: "success",
      complete: "success",
      completed: "success",
      ready: "success",
      denied: "danger",
      failed: "danger",
    };
    return { text: r.status || "Unknown", tone: tones[r.status] || "neutral" };
  }
  const rule = (p: Row) =>
    [...Object.keys(p).filter((k) => p[k] === true), "download: " + (p.download || "deny")]
      .join(", ")
      .replaceAll("_", " ");
</script>

{#snippet card(r: Row)}
  {const s = $derived(status(r))}
  <Card as="article">
    <div class="record">
      <div class="head">
        <div class="name">
          <strong
            >{#if r.artifact}<Link quiet href={artifactUrl(r.artifact)}>{r.artifact}</Link>{:else}{r.name ||
                r.id}{/if}</strong
          >
          <Text tone="muted" size="sm"
            >{#if page === "approvals"}{r.connector} · {live(r) ? "expires" : "expired"} {date(r.expires)}
            {:else if page === "shares"}{r.path || "All files"} · {r.version === "latest"
                ? "follows the latest version"
                : "fixed version"} · {r.expires ? "expires " + date(r.expires) : "no expiry"}
            {:else if page === "transfers"}{[r.direction, r.storage, r.files && count(r.files.length, "file")]
                .filter(Boolean)
                .join(" · ")}
            {:else}{r.id}{/if}</Text
          >
        </div>
        <span class="state"><Badge tone={s.tone}>{s.text}</Badge></span>
      </div>

      {#if page === "approvals"}
        {#if r.reason}<Text>{r.reason}</Text>{/if}
        {#if r.files?.length}<Disclosure
            heading={count(r.files.length, "file") + " · " + formatBytes(total(r.files))}
            defaultOpen={live(r) && r.files.length <= 8}
          >
            <ul>
              {#each r.files.slice(0, 200) as f}<li><span>{f.path}</span><span>{formatBytes(f.size)}</span></li>{/each}
            </ul>
            {#if r.files.length > 200}<Text tone="muted" size="sm">And {r.files.length - 200} more in Details.</Text>{/if}
          </Disclosure>{/if}
        {#if live(r)}<Inline
            ><Button disabled={busy} onclick={() => change("approve", { id: r.id })}>Allow once</Button><Button
              variant="secondary"
              disabled={busy}
              onclick={() => change("deny", { id: r.id })}>Deny</Button
            ></Inline
          >{/if}
      {:else if page === "connections"}
        {#if r.kind === "mcp" && r.policy}<ul>
            {#each Object.entries(r.policy) as [project, p]}<li>
                <span>{project === "*" ? "All projects" : project}</span><span>{rule(p as Row)}</span>
              </li>{/each}
          </ul>{/if}
        {#if !r.revoked && (r.kind === "mcp" || r.id !== me.id)}<Inline>
            {#if r.kind === "mcp"}<Button variant="secondary" size="sm" onclick={() => edit("Access", r)}
                >Edit access</Button
              >{/if}
            {#if r.id !== me.id}<Button
                variant="ghost"
                size="sm"
                onclick={() =>
                  confirm({
                    title: "Revoke connection",
                    description: (r.name || r.id) + " loses access at once and must connect again.",
                    label: "Revoke",
                    op: "revoke_connection",
                    value: { id: r.id },
                  })}>Revoke</Button
              >{/if}
          </Inline>
        {:else if r.id === me.id}<Text tone="muted" size="sm">This browser</Text>{/if}
      {:else if page === "shares"}
        {#if !r.revoked}<Inline>
            {#if !r.active && r.version === "latest"}<Button
                size="sm"
                onclick={() =>
                  run(async () => {
                    const v = await api("get_version", { artifact: r.artifact });
                    edit("Publish version", { id: r.id, version: v.id, manifest: v });
                  })}>Review version</Button
              >{/if}
            <Button
              variant="secondary"
              size="sm"
              onclick={() =>
                confirm({
                  title: "Revoke public link",
                  description: "The link to " + r.artifact + " stops working for everyone.",
                  label: "Revoke",
                  op: "revoke_share",
                  value: { id: r.id },
                })}>Revoke</Button
            >
          </Inline>{/if}
      {:else if page === "transfers"}
        {#if r.status === "uploading" && r.files}<Progress
            label={formatBytes(sent(r)) + " of " + formatBytes(total(r.files))}
            value={(100 * sent(r)) / Math.max(1, total(r.files))}
          />{/if}
        {#if live(r)}<Inline
            >{#if r.actor === me.id && r.storage.startsWith("files")}<Button
                size="sm"
                variant="secondary"
                onclick={() => edit("Upload", { resume: r.id })}>Resume</Button
              >{/if}
            <Button
              size="sm"
              variant="ghost"
              onclick={() =>
                confirm({
                  title: "Cancel transfer",
                  description: "The uploaded parts of " + (r.artifact || r.id) + " are discarded.",
                  label: "Cancel transfer",
                  op: "abort_upload",
                  value: { id: r.id },
                })}>Cancel</Button
            ></Inline
          >{/if}
      {/if}
      <Disclosure heading="Details"><CodeBlock code={pretty(r)} language="json" /></Disclosure>
    </div>
  </Card>
{/snippet}

<Stack>
  {#if !current.length}<EmptyState title={words[2]!} />
  {:else}
    <Heading level={2} size="md">{words[0]} ({current.length})</Heading>
    {#each current as r (r.id)}{@render card(r)}{/each}
  {/if}
  {#if past.length}
    <Heading level={2} size="md">{words[1]} ({past.length})</Heading>
    {#each past.slice(0, limit) as r (r.id)}{@render card(r)}{/each}
    {#if past.length > limit}<div>
        <Button variant="secondary" onclick={() => (limit += 30)}>Show more</Button>
      </div>{/if}
  {/if}
</Stack>

<style>
  .record {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--cf-space-3);
    overflow-wrap: anywhere;
  }
  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--cf-space-3);
  }
  .state {
    flex: none;
    white-space: nowrap;
  }
  .name {
    min-inline-size: 0;
  }
  ul {
    display: grid;
    gap: var(--cf-space-1);
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--cf-font-size-sm);
  }
  li {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 0 var(--cf-space-4);
  }
  li > span:last-child {
    color: var(--cf-color-text-muted);
  }
</style>
