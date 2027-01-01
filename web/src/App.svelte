<script lang="ts">
  import { onMount } from "svelte";
  import {
    Alert,
    AppShell,
    Badge,
    Breadcrumbs,
    Button,
    Card,
    Checkbox,
    Code,
    CodeBlock,
    ConfirmDialog,
    Container,
    CopyButton,
    DescriptionList,
    Dialog,
    EmptyState,
    FileUpload,
    Heading,
    Inline,
    Link,
    Navbar,
    Progress,
    RelativeTime,
    SearchField,
    Section,
    Select,
    Sidebar,
    Skeleton,
    SkipLink,
    Stack,
    Stat,
    Table,
    Tag,
    TagsInput,
    Text,
    Textarea,
    TextField,
    ThemeProvider,
    ThemeToggle,
    ToastProvider,
    toast,
  } from "@cofob2/design-system-svelte";
  import { formatBytes, type TableSort } from "@cofob2/design-system-css";
  import {
    Archive,
    ArrowLeftRight,
    Database,
    Download,
    Files,
    Folder,
    History,
    LayoutDashboard,
    Link2,
    LogOut,
    Plug,
    ShieldCheck,
    Upload,
  } from "@lucide/svelte";
  import { api, request, upload, type Row } from "./api";
  import { base } from "./files";
  import { artifactUrl, count, date, pretty, total, zone } from "./format";
  import ArtifactPage from "./ArtifactPage.svelte";
  import Catalog from "./Catalog.svelte";
  import Policy from "./Policy.svelte";
  import Records from "./Records.svelte";

  const params = new URLSearchParams(location.search);
  const page = location.pathname.split("/")[1] || "overview";
  const share = page === "s" ? location.pathname.split("/")[2] : "";
  const artifact = params.get("artifact") || "";
  const about: Record<string, string> = {
    overview: "",
    projects: "Groups of artifacts. Access rules apply to projects.",
    artifacts: "Everything in the archive, with all versions.",
    transfers: "Uploads and downloads of the CLI, the browser and connected agents.",
    approvals: "Agents with “Ask every time” wait here before they download.",
    shares: "Links that work without an account.",
    connections: "Browsers, command lines and agents with access to the archive.",
    activity: "The last 500 events.",
    storage: "Use of the S3 bucket.",
  };
  const label = (p: string) => p[0]!.toUpperCase() + p.slice(1);

  let me = $state<Row>({}),
    projects = $state<Row[]>([]),
    rows = $state<Row[]>([]),
    versions = $state<Row[]>([]),
    approvals = $state<Row[]>([]),
    names = $state<Row>({}),
    stats = $state<Row>({}),
    info = $state<Row>({}),
    draft = $state<Row>({});
  let error = $state(""),
    busy = $state(false),
    loading = $state(true),
    searching = $state(false);
  let project = $state(params.get("project") || ""),
    query = $state(params.get("q") || ""),
    archived = $state(params.get("archived") === "1"),
    checked = $state<readonly string[]>([]),
    sort = $state<TableSort | null>({ column: "updated", direction: "descending" }),
    filter = $state(""),
    limit = $state(100);
  let modal = $state(""),
    progress = $state(0),
    files = $state<File[]>([]);
  let code = $state(""),
    consent = $state<Row>({}),
    policy = $state<Row>({}),
    done = $state(false);
  type Question = { title: string; description: string; label: string; op: string; value: Row };
  let question = $state.raw<Question>({ title: "", description: "", label: "", op: "", value: {} }),
    asking = $state(false);

  const pending = $derived(approvals.filter((v) => v.status === "pending" && v.expires * 1000 > Date.now()));
  const title = $derived(
    share
      ? info.title || "Shared files"
      : artifact
        ? info.meta?.title || artifact
        : page === "connect"
          ? "Authorize connection"
          : page === "device"
            ? "Sign in on a device"
            : page in about
              ? label(page)
              : "Page not found",
  );
  const filtered = $derived(
    !!(query.trim() || project || archived),
  );
  const events = $derived.by(() => {
    const q = filter.trim().toLowerCase();
    return rows.filter((r) => [r.action, r.target, names[r.actor] || r.actor].join(" ").toLowerCase().includes(q));
  });

  function edit(name: string, data: Row = {}) {
    error = "";
    progress = 0;
    files = [];
    draft = {
      project: "",
      title: "",
      description: "",
      name: "",
      tags: [],
      archived: false,
      until: "",
      ...data,
    };
    policy = JSON.parse(JSON.stringify(data.policy || {}));
    modal = name;
  }
  async function run(fn: () => Promise<any>) {
    error = "";
    busy = true;
    try {
      await fn();
    } catch (e) {
      error = (e as Error).message;
    } finally {
      busy = false;
    }
  }
  let turn = 0;
  async function load() {
    if (share) {
      info = await request("/public/" + share);
      return;
    }
    me = await api("whoami");
    [projects, approvals] = await Promise.all([
      api("list_projects", { archived: true }),
      api("list_approvals"),
    ]);
    if (page === "connect") {
      consent = await api("consent", { request: params.get("request") });
      return;
    }
    if (page === "device" || !(page in about)) return;
    if (artifact) {
      const [a, v] = await Promise.all([api("get_artifact", { artifact }), api("list_versions", { artifact })]);
      info = a;
      versions = v.reverse();
      return;
    }
    if (page === "overview") [rows, stats] = await Promise.all([api("list_artifacts"), api("storage")]);
    else if (page === "artifacts") await search();
    else if (page === "projects") {
      const list: Row[] = await api("list_artifacts", { archived: true });
      rows = projects.map((p) => ({ ...p, count: list.filter((a) => a.project === p.id).length }));
    } else if (page === "approvals")
      rows = [...approvals].sort(
        (a, b) => Number(b.id === params.get("request")) - Number(a.id === params.get("request")),
      );
    else if (page === "storage") info = await api("storage");
    else if (page === "activity") {
      const [list, connections] = await Promise.all([api("events"), api("connections")]);
      names = Object.fromEntries(connections.map((c: Row) => [c.id, c.name]));
      rows = list;
    } else rows = await api(page);
  }
  async function search() {
    const current = ++turn;
    searching = true;
    try {
      const list = await api(query.trim() ? "search" : "list_artifacts", { project, archived, query });
      // A slow answer must not replace a newer one.
      if (current !== turn) return;
      rows = list;
      checked = [];
      const p = new URLSearchParams();
      if (query.trim()) p.set("q", query.trim());
      if (project) p.set("project", project);
      if (archived) p.set("archived", "1");
      history.replaceState(null, "", "/artifacts" + (p.size ? "?" + p : ""));
    } finally {
      if (current === turn) searching = false;
    }
  }
  const apply = () => run(search);
  function clear() {
    query = project = "";
    archived = false;
    void apply();
  }
  onMount(() => {
    void run(load).finally(() => (loading = false));
  });
  async function act(op: string, v: Row = {}) {
    await api(op, v);
    modal = "";
    await load();
    toast("Saved", { tone: "success" });
  }
  const change = (op: string, v: Row = {}) => run(() => act(op, v));
  function confirm(q: Question) {
    question = q;
    asking = true;
  }
  function submit() {
    return run(async () => {
      if (modal === "New project") await api("create_project", draft);
      if (modal === "Edit project") await api("update_project", draft);
      if (modal === "Edit artifact") await api("update_artifact", { ...draft, artifact });
      if (modal === "Upload") await upload(draft, files, (v) => (progress = v));
      if (modal === "External artifact") await api("save_fileless", draft);
      if (modal === "Access") await api("set_policy", { id: draft.id, policy });
      if (modal === "Share") {
        const { title, description, path, latest, version } = draft;
        draft = await api("create_share", {
          title,
          description,
          path,
          latest,
          version: version.id,
          artifact,
          expires: draft.until ? Math.floor(Date.parse(draft.until) / 1000) : null,
        });
        modal = "Public link";
        return;
      }
      if (modal === "Publish version") await api("publish_latest", draft);
      const uploaded = modal === "Upload";
      modal = "";
      await load();
      toast(uploaded ? "Uploaded" : "Saved", { tone: "success" });
    });
  }
  function decide(allow: boolean) {
    return run(async () => {
      const r = await api("decide", { allow, request: params.get("request"), code, policy });
      if (r.redirect) location.href = r.redirect;
      else done = true;
    });
  }
  const startRecord = (external: boolean) =>
    edit(external ? "External artifact" : "Upload", {
      project: info.project || project || projects.find((p) => !p.archived)?.id || projects[0]?.id,
      name: artifact.split("/")[1] || "",
      title: info.meta?.title || "",
      description: info.meta?.description || "",
      tags: [...(info.meta?.tags || [])],
      storage: external ? info.meta?.storage || "" : "files",
    });
  const startUpload = () => startRecord(false);
  const signOut = () =>
    run(async () => {
      await api("logout");
      location.href = "/auth/login";
    });
</script>

<svelte:head><title>{title === "cfbartifacts" ? title : title + " · cfbartifacts"}</title></svelte:head>
<svelte:window
  onbeforeunload={(e) => {
    if (busy && modal === "Upload") e.preventDefault();
  }}
/>

{#snippet overviewIcon()}<LayoutDashboard size={17} />{/snippet}
{#snippet projectsIcon()}<Folder size={17} />{/snippet}
{#snippet artifactsIcon()}<Files size={17} />{/snippet}
{#snippet transfersIcon()}<ArrowLeftRight size={17} />{/snippet}
{#snippet approvalsIcon()}<ShieldCheck size={17} />{/snippet}
{#snippet sharesIcon()}<Link2 size={17} />{/snippet}
{#snippet connectionsIcon()}<Plug size={17} />{/snippet}
{#snippet activityIcon()}<History size={17} />{/snippet}
{#snippet storageIcon()}<Database size={17} />{/snippet}
{#snippet brand()}<span class="brand"><Archive size={20} aria-hidden="true" />cfbartifacts</span>{/snippet}
{#snippet actions()}<ThemeToggle />{/snippet}
{#snippet foot()}<Button variant="ghost" size="sm" onclick={signOut}
    >{#snippet leading()}<LogOut size={16} />{/snippet}Sign out</Button
  >{/snippet}

<ThemeProvider
  ><ToastProvider>
    <AppShell width="wide">
      <SkipLink />
      <Navbar brand="cfbartifacts" brandContent={brand} collapseAt="never" brandHref={share ? location.pathname : "/overview"} {actions} />
      {#if !share}
        {const icons = {
          overview: overviewIcon,
          projects: projectsIcon,
          artifacts: artifactsIcon,
          transfers: transfersIcon,
          approvals: approvalsIcon,
          shares: sharesIcon,
          connections: connectionsIcon,
          activity: activityIcon,
          storage: storageIcon,
        }}
        <Sidebar
          footer={foot}
          groups={[
            { id: "archive", label: "Archive", links: ["overview", "projects", "artifacts", "transfers"] },
            { id: "access", label: "Access", links: ["approvals", "shares", "connections"] },
            { id: "system", label: "System", links: ["activity", "storage"] },
          ].map((g) => ({
            ...g,
            links: g.links.map((p) => ({
              label: label(p),
              href: "/" + p,
              current: page === p,
              badge: p === "approvals" && pending.length ? pending.length : undefined,
              icon: icons[p as keyof typeof icons],
            })),
          }))}
        />
      {/if}
      <main id="main-content" tabindex="-1">
        <Container
          ><Section
            ><Stack gap="lg">
              <header class="top">
                <div class="titles">
                  {#if artifact}<Breadcrumbs
                      items={[
                        { label: "Artifacts", href: "/artifacts" },
                        {
                          label: artifact.split("/")[0]!,
                          href: "/artifacts?project=" + encodeURIComponent(artifact.split("/")[0]!),
                        },
                        { label: artifact.split("/")[1] || artifact },
                      ]}
                    />{/if}
                  <Heading level={1} size="lg">{title}</Heading>
                  {#if !share && !artifact && about[page]}<Text tone="muted">{about[page]}</Text>{/if}
                </div>
                {#if page === "projects"}<Button onclick={() => edit("New project")}>New project</Button>
                {:else if artifact && info.id}
                  <div class="buttons">
                    <Button variant="secondary" onclick={() => edit("Edit artifact", info.meta)}>Edit</Button>
                    <Button
                      variant="secondary"
                      disabled={busy}
                      onclick={() => change(info.archived ? "unarchive" : "archive", { artifact })}
                      >{info.archived ? "Restore" : "Archive"}</Button
                    >
                    <Button variant="secondary" onclick={() => startRecord(true)}>Record external version</Button>
                    <Button onclick={startUpload}
                      >{#snippet leading()}<Upload size={16} />{/snippet}Upload version</Button
                    >
                  </div>
                {:else if !artifact && ["artifacts", "overview"].includes(page)}
                  <div class="buttons">
                  <Button variant="secondary" disabled={!projects.length} onclick={() => startRecord(true)}>Record external</Button>
                  <Button disabled={!projects.length} onclick={startUpload}
                    >{#snippet leading()}<Upload size={16} />{/snippet}Upload</Button
                  >
                  </div>
                {/if}
              </header>

              {#if error && !modal}<Alert tone="danger" title="Something went wrong">{error}</Alert>{/if}

              {#if loading}
                <div class="loading" role="status">
                  <span class="cf-visually-hidden">Loading</span>
                  {#each [40, 90, 75, 85, 60] as width}<Skeleton width={width + "%"} height="1.75rem" />{/each}
                </div>
              {:else if share}
                {#if info.description}<Text>{info.description}</Text>{/if}
                {#if info.files}
                  <Text tone="muted">{count(info.files.length, "file")} · {formatBytes(total(info.files))}</Text>
                  <ul class="shared">
                    {#each info.files as f, i}
                      <li>
                        <div>
                          <a
                            href={"/public/" + share + "/" + i + "?version=" + encodeURIComponent(info.version)}
                            download={base(f.path)}><Download size={18} aria-hidden="true" />{f.path}</a
                          >
                          <Text as="span" tone="muted" size="sm">{formatBytes(f.size)}</Text>
                        </div>
                        {#if f.sha256}<div class="hash">
                            <span>SHA-256 <code>{f.sha256}</code></span>
                            <CopyButton size="sm" variant="ghost" iconOnly copyLabel="Copy SHA-256" value={f.sha256} />
                          </div>{/if}
                      </li>
                    {/each}
                  </ul>
                {/if}
              {:else if page === "connect" || page === "device"}
                <div class="consent">
                  <Card>
                    <Stack>
                      {#if done}<Alert tone="success">Request processed. Return to your terminal.</Alert>
                      {:else if page === "device" && !consent.kind}
                        <form
                          onsubmit={(e) => {
                            e.preventDefault();
                            void run(async () => {
                              consent = await api("consent", { code });
                            });
                          }}
                        >
                          <Stack align="start">
                            <TextField
                              label="Device code"
                              description="Your terminal shows this code."
                              bind:value={code}
                              placeholder="ABCD-EFGH"
                              autocomplete="off"
                              autocapitalize="characters"
                            />
                            <Button type="submit" loading={busy}>Check code</Button>
                          </Stack>
                        </form>
                      {:else if consent.kind}
                        <Heading level={2} size="md">{consent.name}</Heading>
                        {#if code}<Text>Confirm that your terminal shows <strong>{code}</strong>.</Text>{/if}
                        {#if consent.redirect}<Code>{consent.redirect}</Code>{/if}
                        {#if consent.kind === "cli"}<Alert tone="warning"
                            >This device will have owner access to all projects, files, download approvals and public
                            links.</Alert
                          >
                        {:else}<Policy {projects} bind:policy />{/if}
                        <Inline
                          ><Button
                            disabled={busy || (consent.kind === "mcp" && !Object.keys(policy).length)}
                            onclick={() => decide(true)}>Allow</Button
                          ><Button variant="secondary" disabled={busy} onclick={() => decide(false)}>Deny</Button
                          ></Inline
                        >
                      {/if}
                    </Stack>
                  </Card>
                </div>
              {:else if !(page in about)}
                <EmptyState title="Nothing here" description="This address does not belong to a page of the archive."
                  >{#snippet action()}<Button href="/overview">Open overview</Button>{/snippet}</EmptyState
                >
              {:else if artifact}
                {#if info.id}
                  {#if info.archived || info.meta?.description || info.meta?.tags?.length}<div class="about">
                      {#if info.archived}<div><Badge>Archived</Badge></div>{/if}
                      {#if info.meta?.description}<Text>{info.meta.description}</Text>{/if}
                      {#if info.meta?.tags?.length}<Inline
                          >{#each info.meta.tags as tag}<Tag>{tag}</Tag>{/each}</Inline
                        >{/if}
                    </div>{/if}
                  {#key versions}<ArtifactPage
                      {info}
                      {versions}
                      onshare={(version) =>
                        edit("Share", { title, latest: false, path: "", version, files: version.files })}
                    />{/key}
                {/if}
              {:else if page === "overview"}
                {#if pending.length}<Alert tone="warning"
                    ><Link href="/approvals">{count(pending.length, "download")} awaiting approval</Link></Alert
                  >{/if}
                <div class="stats">
                  <Stat label="Projects" value={projects.length} />
                  <Stat label="Artifacts" value={rows.length} />
                  <Stat label="Versions" value={stats.versions || 0} />
                  <Stat label="Stored" value={formatBytes(stats.bytes || 0)} />
                  <Stat label="Reused" value={formatBytes(stats.reused || 0)} />
                </div>
                <div class="top">
                  <Heading level={2} size="md">Recent artifacts</Heading>
                  <Link href="/artifacts">All artifacts</Link>
                </div>
                {#if rows.length}<Catalog {rows} limit={10} {sort} />
                {:else}{@render empty()}{/if}
              {:else if page === "artifacts"}
                <div class="tools">
                  <div class="search">
                    <SearchField
                      label="Search"
                      placeholder="Title, file name or tag"
                      bind:value={query}
                      onSearch={apply}
                      onValueChange={(v) => {
                        if (!v) void apply();
                      }}
                    />
                  </div>
                  <Select
                    label="Project"
                    options={[
                      { value: "", label: "All projects" },
                      ...projects.map((p) => ({ value: p.id, label: p.meta?.title || p.id })),
                    ]}
                    bind:value={() => project, (v) => (project = v || "")}
                    onchange={apply}
                  />
                  <div class="sort">
                    <Select
                      label="Sort by"
                      options={[
                        { value: "updated", label: "Updated" },
                        { value: "size", label: "Size" },
                        { value: "name", label: "Name" },
                      ]}
                      bind:value={
                        () => sort?.column || "updated",
                        (v) =>
                          (sort = { column: v || "updated", direction: v === "name" ? "ascending" : "descending" })
                      }
                    />
                  </div>
                  <Button variant="secondary" loading={searching} onclick={apply}>Search</Button>
                  <div class="include">
                    <Checkbox label="Include archived" bind:checked={archived} onchange={apply} />
                  </div>
                </div>
                <div class="result">
                  <Text as="span" tone="muted" size="sm" role="status"
                    >{checked.length ? checked.length + " selected" : count(rows.length, "result")}</Text
                  >
                  {#if checked.length}
                    <Button variant="ghost" size="sm" onclick={() => (checked = [])}>Clear selection</Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      loading={busy}
                      onclick={() =>
                        run(async () => {
                          const ids = [...checked];
                          try {
                            for (const id of ids) await api("archive", { artifact: id });
                            toast(count(ids.length, "artifact") + " archived", { tone: "success" });
                          } finally {
                            await search();
                          }
                        })}>Archive selected</Button
                    >
                  {:else if filtered}<Button variant="ghost" size="sm" onclick={clear}>Clear filters</Button>{/if}
                </div>
                {#if rows.length}<div aria-busy={searching} class={{ stale: searching }}>
                    <Catalog {rows} selectable bind:checked bind:sort />
                  </div>
                {:else if filtered}<EmptyState
                    title="No matching artifacts"
                    description="Change the search or the filters."
                  />
                {:else}{@render empty()}{/if}
              {:else if page === "projects"}
                {#if rows.length}<Catalog
                    {rows}
                    bind:sort
                    onedit={(row) =>
                      edit("Edit project", { ...row.meta, project: row.id, archived: !!row.archived })}
                  />
                {:else}{@render empty()}{/if}
              {:else if page === "activity"}
                <div class="tools">
                  <div class="search">
                    <SearchField
                      label="Filter events"
                      placeholder="Action, artifact or connection"
                      bind:value={filter}
                      onValueChange={() => (limit = 100)}
                    />
                  </div>
                </div>
                {#if events.length}
                  <Table label="Activity" minWidth="0" headerTone="muted" striped={false}>
                    <thead
                      ><tr
                        ><th scope="col">Event</th><th scope="col" class="wide">Connection</th><th scope="col">Time</th
                        ></tr
                      ></thead
                    >
                    <tbody>
                      {#each events.slice(0, limit) as r, i (r.id || i)}
                        {const failed = $derived(r.action.startsWith("failed "))}
                        <tr>
                          <td class="event"
                            ><strong>{r.action.replace(/^failed /, "").replaceAll("_", " ")}</strong>
                            {#if failed}<Badge size="sm" tone="danger">Failed</Badge>{/if}
                            {#if /^[^/]+\/[^/]+$/.test(r.target || "")}<Link href={artifactUrl(r.target)}>{r.target}</Link
                              >{:else if r.target}<Text as="span" tone="muted">{r.target}</Text>{/if}</td
                          >
                          <td class="wide event">{names[r.actor] || r.actor}</td>
                          <td title={date(r.time)}><RelativeTime value={r.time} timeZone={zone} /></td>
                        </tr>
                      {/each}
                    </tbody>
                  </Table>
                  {#if events.length > limit}<div>
                      <Button variant="secondary" onclick={() => (limit += 100)}>Show more</Button>
                    </div>{/if}
                {:else}<EmptyState title={filter ? "No matching events" : "No events"} />{/if}
              {:else if page === "storage"}
                <div class="stats">
                  <Stat label="Stored" value={formatBytes(info.bytes || 0)} />
                  <Stat label="Reused" value={formatBytes(info.reused || 0)} description="Not stored a second time" />
                  <Stat label="Versions" value={info.versions || 0} />
                  <Stat label="Records" value={info.records || 0} />
                </div>
                <DescriptionList
                  layout="side-by-side"
                  divided
                  items={[
                    { term: "Bucket", description: info.bucket || "—" },
                    { term: "Prefix", description: info.prefix || "—" },
                    { term: "Region", description: info.region || "—" },
                  ]}
                />
                <Stack align="start" gap="sm">
                  <Heading level={2} size="md">Index</Heading>
                  <Text tone="muted"
                    >The local index is a copy of the metadata in the bucket. Rebuild it if something is missing.</Text
                  >
                  <Button variant="secondary" loading={busy} onclick={() => change("sync")}>Rebuild index</Button>
                </Stack>
              {:else}
                <Records {page} {rows} {me} {busy} {change} {confirm} {edit} {run} />
              {/if}
            </Stack></Section
          ></Container
        >
      </main>

      <Dialog
        title={modal || "Details"}
        fullScreenOnMobile={["Access", "Publish version", "Upload"].includes(modal)}
        open={!!modal}
        onOpenChange={(v) => {
          // An upload stops if the dialog goes away with its files.
          if (!v && !(busy && modal === "Upload")) modal = "";
        }}
      >
        <form
          id="dialog-form"
          onsubmit={(e) => {
            e.preventDefault();
            if (!busy) void submit();
          }}
        >
          <Stack>
            {#if error && modal}<Alert tone="danger">{error}</Alert>{/if}
            {#if modal === "Access"}<Policy {projects} bind:policy />
            {:else if modal === "Public link"}<Text>Save this link now. Only its hash is stored.</Text><code
                class="link">{draft.url}</code
              ><div><CopyButton value={draft.url} copyLabel="Copy link" /></div>
            {:else if modal === "Publish version"}<Alert tone="warning"
                >Make this version available to anyone with the link?</Alert
              >
              <CodeBlock code={pretty(draft.manifest)} language="json" />
            {:else if modal}
              {#if !draft.resume}
                {#if modal === "New project"}<TextField
                    label="Project slug"
                    description="A short name for addresses and the CLI. It cannot change."
                    bind:value={draft.project}
                  />{/if}
                {#if modal === "Upload" || modal === "External artifact"}
                  <Select
                    label="Project"
                    options={projects.map((p) => ({ label: p.id, value: p.id }))}
                    bind:value={draft.project}
                  />
                  <TextField
                    label="Artifact slug"
                    bind:value={draft.name}
                    description="Use an existing slug to create a new version."
                  />
                  {#if modal === "External artifact"}
                    <Textarea
                      label="Storage location"
                      description="Where is the artifact kept? The catalog shows this note. Omit credentials and signed links. No files will be copied."
                      bind:value={draft.storage}
                    />
                  {:else}<Select
                    label="Storage"
                    options={[
                      { value: "files", label: "Files" },
                      { value: "files-dedup", label: "Reuse unchanged files" },
                    ]}
                    bind:value={draft.storage}
                  />{/if}
                {/if}
                <TextField label="Title" bind:value={draft.title} />
                <Textarea label="Description" bind:value={draft.description} />
                {#if modal === "Edit project"}<Checkbox label="Archived" bind:checked={draft.archived} />{/if}
                {#if modal === "Share"}
                  <Alert tone="warning">Anyone with the link will be able to download this selection.</Alert>
                  <Select
                    label="Selection"
                    bind:value={draft.path}
                    options={[
                      { label: "All files", value: "" },
                      ...(draft.files || []).map((f: Row) => ({ label: f.path, value: f.path })),
                    ]}
                  />
                  <Checkbox label="Follow the latest version" bind:checked={draft.latest} />
                  <TextField label="Expires (optional)" type="datetime-local" bind:value={draft.until} />
                {:else}<TagsInput label="Tags" bind:value={draft.tags} />{/if}
              {:else}<Text>Select the same files again to continue the upload.</Text>{/if}
              {#if modal === "Upload"}<FileUpload label="Files" multiple disabled={busy} bind:files />{#if busy}<Progress
                    label={progress ? "Uploading" : "Checking files"}
                    value={progress || undefined}
                  />{/if}{/if}
            {/if}
          </Stack>
        </form>
        {#snippet footer()}
          {#if modal === "Public link"}<Button onclick={() => (modal = "")}>Done</Button>
          {:else}
            <Button variant="secondary" disabled={busy} onclick={() => (modal = "")}>Cancel</Button>
            <Button
              type="submit"
              form="dialog-form"
              loading={busy}
              disabled={(modal === "Upload" && !files.length) || (modal === "External artifact" && (!draft.storage?.trim() || !draft.title?.trim()))}
              >{modal === "Share"
                ? "Create public link"
                : modal === "Upload"
                  ? "Upload"
                  : modal === "Publish version"
                    ? "Publish"
                    : modal === "New project"
                      ? "Create project"
                      : "Save"}</Button
            >
          {/if}
        {/snippet}
      </Dialog>
      <ConfirmDialog
        bind:open={asking}
        title={question.title}
        description={question.description}
        confirmLabel={question.label}
        cancelLabel="Keep"
        tone="danger"
        onConfirm={() => act(question.op, question.value)}
        formatError={(e) => (e as Error).message}
      />
    </AppShell></ToastProvider
  ></ThemeProvider
>

{#snippet empty()}
  {#if projects.length}<EmptyState
      title="No artifacts yet"
      description="Upload files here, or connect the CLI or an agent."
      >{#snippet action()}<Button variant="secondary" onclick={startUpload}>Upload files</Button>{/snippet}</EmptyState
    >
  {:else}<EmptyState title="Create your first project" description="Each artifact belongs to a project."
      >{#snippet action()}<Button variant="secondary" onclick={() => edit("New project")}>Create project</Button
        >{/snippet}</EmptyState
    >{/if}
{/snippet}

<style>
  main {
    min-inline-size: 0;
    overflow-wrap: anywhere;
  }
  .brand {
    display: inline-flex;
    align-items: center;
    gap: var(--cf-space-2);
  }
  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--cf-space-3) var(--cf-space-4);
  }
  .titles {
    display: grid;
    gap: var(--cf-space-1);
    min-inline-size: 0;
    flex: 1 1 16rem;
  }
  .buttons,
  .result {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--cf-space-2);
  }
  .result {
    min-block-size: 2.25rem;
  }
  .about {
    display: grid;
    gap: var(--cf-space-3);
    max-inline-size: 48rem;
  }
  .stats {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(8rem, 1fr));
    gap: var(--cf-space-4);
  }
  .tools {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: var(--cf-space-3);
  }
  .search {
    flex: 1 1 18rem;
  }
  .sort {
    display: none;
  }
  .include {
    display: flex;
    align-items: center;
    min-block-size: 2.5rem;
  }
  .stale {
    opacity: 0.6;
  }
  .loading {
    display: grid;
    gap: var(--cf-space-4);
  }
  .consent {
    max-inline-size: 42rem;
  }
  .event {
    overflow-wrap: anywhere;
  }
  .link {
    overflow-wrap: anywhere;
  }
  .shared {
    display: grid;
    margin: 0;
    padding: 0;
    list-style: none;
    border: 1px solid var(--cf-color-border);
    border-radius: var(--cf-radius-lg);
  }
  .shared li {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--cf-space-1);
    padding: var(--cf-space-3) var(--cf-space-4);
  }
  .shared li + li {
    border-block-start: 1px solid var(--cf-color-border);
  }
  .shared li > div:first-child {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: var(--cf-space-1) var(--cf-space-4);
  }
  .shared a {
    display: inline-flex;
    align-items: center;
    gap: var(--cf-space-2);
    color: var(--cf-color-accent);
    font-weight: var(--cf-font-weight-medium);
  }
  .shared a :global(svg) {
    flex: none;
  }
  .hash code {
    font-family: var(--cf-font-mono);
  }
  .hash {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--cf-space-2);
    color: var(--cf-color-text-muted);
    font-size: var(--cf-font-size-xs);
  }
  @media (width < 48rem) {
    .sort {
      display: block;
    }
    .wide {
      display: none;
    }
  }
</style>
