<script lang="ts">
  import { onMount } from "svelte";
  import {
    AppShell,
    Sidebar,
    SkipLink,
    ThemeProvider,
    ThemeToggle,
    ToastProvider,
    Container,
    Section,
    Stack,
    Inline,
    Heading,
    Text,
    Button,
    SearchField,
    Table,
    TextField,
    Textarea,
    TagsInput,
    Select,
    Checkbox,
    FileUpload,
    Progress,
    Badge,
    Alert,
    DescriptionList,
    Stat,
    Dialog,
    Timeline,
    Tree,
    Spinner,
    CopyButton,
    EmptyState,
    Link,
    toast,
  } from "@cofob2/design-system-svelte";
  import { formatBytes } from "@cofob2/design-system-css";
  import {
    Archive,
    Folder,
    Files,
    ArrowLeftRight,
    ShieldCheck,
    Link2,
    Plug,
    History,
    Database,
    LayoutDashboard,
  } from "@lucide/svelte";
  import { api, request, upload, tree, type Row } from "./api";
  import Policy from "./Policy.svelte";
  const params = new URLSearchParams(location.search);
  const page = location.pathname.split("/")[1] || "overview";
  const share = page === "s" ? location.pathname.split("/")[2] : "";
  const artifact = params.get("artifact") || "";
  const project = params.get("project") || "";
  const pages = [
    "Overview",
    "Projects",
    "Artifacts",
    "Transfers",
    "Approvals",
    "Shares",
    "Connections",
    "Activity",
    "Storage",
  ];

  let me = $state<Row>({}),
    projects = $state<Row[]>([]),
    rows = $state<Row[]>([]),
    versions = $state<Row[]>([]);
  let approvals = $state<Row[]>([]),
    stats = $state<Row>({}),
    info = $state<Row>({}),
    draft = $state<Row>({});
  let version = $state(""),
    selected = $state<string[]>([]),
    error = $state(""),
    busy = $state(false),
    loading = $state(true);
  let query = $state(""),
    sort = $state("updated"),
    archived = $state(false),
    checked = $state<string[]>([]);
  let modal = $state(""),
    progress = $state(0),
    files = $state<File[]>([]),
    preview = $state(""),
    picture = $state("");
  let code = $state(""),
    consent = $state<Row>({}),
    policy = $state<Row>({}),
    done = $state(false);
  let ver = $derived(versions.find((v) => v.id === version));
  let pending = $derived(approvals.filter((v) => v.status === "pending" && v.expires * 1000 > Date.now()));
  let title = $derived(
    share
      ? info.title || "Shared files"
      : artifact
        ? info.meta?.title || artifact
        : page === "connect"
          ? "Authorize connection"
          : page === "device"
            ? "Sign in on a device"
            : pages.find((p) => p.toLowerCase() === page) || "Archive",
  );
  const sorted = $derived(
    [...rows].sort((a, b) =>
      sort === "size"
        ? (b.size || 0) - (a.size || 0)
        : sort === "name"
          ? a.id.localeCompare(b.id)
          : (b.updated || b.created || "").localeCompare(a.updated || a.created || ""),
    ),
  );
  const pretty = (v: any) => JSON.stringify(v, null, 2);
  const date = (v: any) => (v ? new Date(typeof v === "number" ? v * 1000 : v).toLocaleString() : "—");
  const fields = (v: Row) =>
    Object.entries(v)
      .filter(([, v]) => v !== null && v !== "")
      .map(([term, x]) => ({ term, description: typeof x === "object" ? pretty(x) : String(x) }));
  const url = (id: string) => "/artifacts?artifact=" + encodeURIComponent(id);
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
    if (page === "device") return;
    if (artifact) {
      [info, versions] = await Promise.all([
        api("get_artifact", { artifact }),
        api("list_versions", { artifact }),
      ]);
      versions.reverse();
      version = versions[0]?.id || "";
      return;
    }
    if (page === "overview" || page === "artifacts") {
      rows = await api(query.trim() ? "search" : "list_artifacts", { project, archived, query });
      if (page === "overview") stats = await api("storage");
    } else if (page === "projects") rows = projects;
    else if (page === "approvals")
      rows = approvals.sort(
        (a, b) => Number(b.id === params.get("request")) - Number(a.id === params.get("request")),
      );
    else if (page === "storage") info = await api("storage");
    else rows = await api(page === "activity" ? "events" : page);
  }
  onMount(() => {
    void run(load).finally(() => (loading = false));
  });
  async function change(op: string, v: Row = {}) {
    await run(async () => {
      await api(op, v);
      modal = "";
      await load();
      toast("Saved", { tone: "success" });
    });
  }
  function submit() {
    return run(async () => {
      if (modal === "New project") await api("create_project", draft);
      if (modal === "Edit project") await api("update_project", draft);
      if (modal === "Edit artifact") await api("update_artifact", { ...draft, artifact });
      if (modal === "Upload") await upload(draft, files, (v) => (progress = v));
      if (modal === "Access") await api("set_policy", { id: draft.id, policy });
      if (modal === "Share") {
        draft = await api("create_share", {
          ...draft,
          artifact,
          version,
          expires: draft.until ? Math.floor(Date.parse(draft.until) / 1000) : null,
        });
        modal = "Public link";
        return;
      }
      if (modal === "Publish version") await api("publish_latest", draft);
      modal = "";
      await load();
      toast("Saved", { tone: "success" });
    });
  }
  function decide(allow: boolean) {
    return run(async () => {
      const r = await api("decide", { allow, request: params.get("request"), code, policy });
      if (r.redirect) location.href = r.redirect;
      else done = true;
    });
  }
  function getFile(f: Row) {
    return run(async () => {
      const t = await api("prepare_download", { artifact, version, path: f.path });
      const r = await fetch("/transfer/files/0", { headers: { Authorization: "Bearer " + t.ticket } });
      if (!r.ok) throw Error("Download failed");
      const blob = await r.blob();
      {
        preview = "";
        if (picture) URL.revokeObjectURL(picture);
        picture = "";
        if (/^image\/(png|jpeg|webp|gif)$/.test(f.mime))
          picture = URL.createObjectURL(blob.slice(0, blob.size, f.mime));
        else preview = await blob.text();
        edit("Preview", { path: f.path });
      }
    });
  }
</script>

{#snippet icon0()}<LayoutDashboard size={17} />{/snippet}
{#snippet icon1()}<Folder size={17} />{/snippet}
{#snippet icon2()}<Files size={17} />{/snippet}
{#snippet icon3()}<ArrowLeftRight size={17} />{/snippet}
{#snippet icon4()}<ShieldCheck size={17} />{/snippet}
{#snippet icon5()}<Link2 size={17} />{/snippet}
{#snippet icon6()}<Plug size={17} />{/snippet}
{#snippet icon7()}<History size={17} />{/snippet}
{#snippet icon8()}<Database size={17} />{/snippet}
{#snippet brand()}<Inline><Archive size={20} /><strong>cfbartifacts</strong></Inline>{/snippet}
{#snippet foot()}<Stack
    ><ThemeToggle /><Button
      variant="secondary"
      onclick={() =>
        run(async () => {
          await api("logout");
          location.href = "/auth/login";
        })}>Sign out</Button
    ></Stack
  >{/snippet}
<ThemeProvider
  ><ToastProvider
    ><AppShell width="wide"
      ><SkipLink />
      <div class={{ layout: !share }}>
        {#if !share}
          <Sidebar
            header={brand}
            footer={foot}
            groups={[
              {
                id: "archive",
                links: pages.map((label, i) => ({
                  label,
                  href: "/" + label.toLowerCase(),
                  current: page === label.toLowerCase(),
                  badge: label === "Approvals" && pending.length ? pending.length : undefined,
                  icon: [icon0, icon1, icon2, icon3, icon4, icon5, icon6, icon7, icon8][i],
                })),
              },
            ]}
          />
        {/if}
        <main id="main-content" tabindex="-1">
          <Container
            ><Section
              ><Stack>
                <div class="top">
                  <Heading level={1} size="2xl">{title}</Heading>
                  {#if share}<ThemeToggle />
                  {:else if page === "projects"}<Button onclick={() => edit("New project")}
                      >New project</Button
                    >
                  {:else if ["artifacts", "overview"].includes(page)}
                    <Button
                      disabled={!projects.length}
                      onclick={() =>
                        edit("Upload", {
                          project: info.project || project || projects[0]?.id,
                          name: artifact.split("/")[1] || "",
                          title: info.meta?.title || "",
                          storage: "files",
                        })}>Upload</Button
                    >
                  {/if}
                </div>
                {#if error && !modal}<Alert tone="danger">{error}</Alert>{/if}
                {#if loading}<Spinner aria-label="Loading" />
                {:else if share}
                  <Text>{info.description}</Text>
                  {#each info.files || [] as f, i}
                    <Inline
                      ><a
                        href={"/public/" + share + "/" + i + "?version=" + info.version}
                        download={f.path.split("/").pop()}>{f.path}</a
                      ><Text tone="muted">{formatBytes(f.size)}</Text></Inline
                    >
                    <code>{f.sha256}</code>
                  {/each}
                {:else if page === "connect" || page === "device"}
                  {#if done}<Alert tone="success">Request processed. Return to your terminal.</Alert>
                  {:else if page === "device" && !consent.kind}
                    <TextField label="Device code" bind:value={code} placeholder="ABCD-EFGH" />
                    <Button
                      onclick={() =>
                        run(async () => {
                          consent = await api("consent", { code });
                        })}>Check code</Button
                    >
                  {:else if consent.kind}
                    <Heading level={2} size="lg">{consent.name}</Heading>
                    {#if code}<Text>Confirm that your terminal shows <strong>{code}</strong>.</Text>{/if}
                    {#if consent.redirect}<code>{consent.redirect}</code>{/if}
                    {#if consent.kind === "cli"}<Alert tone="warning"
                        >This device will have owner access to all projects, files, download approvals and
                        public links.</Alert
                      >
                    {:else}<Policy {projects} bind:policy />{/if}
                    <Inline
                      ><Button
                        disabled={busy || (consent.kind === "mcp" && !Object.keys(policy).length)}
                        onclick={() => decide(true)}>Allow</Button
                      ><Button variant="secondary" onclick={() => decide(false)}>Deny</Button></Inline
                    >
                  {/if}
                {:else if artifact}
                  <Inline
                    ><Link href={"/artifacts?project=" + info.project}>{info.project}</Link><code
                      >{artifact}</code
                    >
                    <Button variant="secondary" onclick={() => edit("Edit artifact", info.meta)}>Edit</Button>
                    <Button
                      variant="secondary"
                      onclick={() => change(info.archived ? "unarchive" : "archive", { artifact })}
                      >{info.archived ? "Restore" : "Archive"}</Button
                    >
                  </Inline>
                  <Text>{info.meta?.description || ""}</Text>
                  <Inline
                    >{#each info.meta?.tags || [] as tag}<Badge>{tag}</Badge>{/each}</Inline
                  >
                  {#if ver}
                    <Inline
                      ><Select
                        label="Version"
                        options={versions.map((v) => ({
                          label: "v" + v.number + " · " + date(v.completed),
                          value: v.id,
                        }))}
                        bind:value={version}
                      />
                      <Badge>{ver.storage}</Badge>
                      <Button
                        variant="secondary"
                        disabled={ver.storage === "tar-zst-incremental"}
                        onclick={() => edit("Share", { title, latest: false, path: "" })}>Share</Button
                      ></Inline
                    >
                    <Table label="Version files"
                      ><thead
                        ><tr
                          ><th scope="col">File</th><th scope="col">Size</th><th scope="col">Actions</th></tr
                        ></thead
                      >
                      <tbody
                        >{#each ver.files as f}<tr
                            ><td>{f.path}</td><td>{formatBytes(f.size)}</td><td
                              ><Inline>
                                <a
                                  download={f.path.split("/").pop()}
                                  href={"/file/" + artifact + "/" + ver.id + "/" + ver.files.indexOf(f)}
                                  >Download</a
                                >
                                {#if f.size <= 5242880 && /^(image|text)\/|json/.test(f.mime)}<Button
                                    variant="secondary"
                                    onclick={() => getFile(f)}>Preview</Button
                                  >{/if}
                              </Inline></td
                            ></tr
                          >{/each}</tbody
                      ></Table
                    >
                    <Heading level={2} size="lg">Contents</Heading>
                    <Tree
                      label="Files"
                      items={tree(ver.entries?.length ? ver.entries : ver.files)}
                      bind:value={selected}
                    />
                    <Heading level={2} size="lg">Version details</Heading>
                    <DescriptionList
                      layout="side-by-side"
                      items={fields({
                        ...ver.meta,
                        connector: ver.connector,
                        submitted: ver.submitted,
                        completed: ver.completed,
                        parent: ver.parent,
                        restore: ver.restore,
                      })}
                    />
                    <details>
                      <summary>Manifest</summary>
                      <pre>{pretty(ver)}</pre>
                    </details>
                  {/if}
                {:else if page === "overview" || page === "artifacts" || page === "projects"}
                  {#if page === "overview"}
                    <div class="stats">
                      <Stat label="Projects" value={projects.length} /><Stat
                        label="Artifacts"
                        value={rows.length}
                      />
                      <Stat label="Versions" value={stats.versions || 0} /><Stat
                        label="Stored"
                        value={formatBytes(stats.bytes || 0)}
                      />
                      <Stat label="Reused" value={formatBytes(stats.reused || 0)} />
                    </div>
                    {#if pending.length}<Alert
                        ><Link href="/approvals">{pending.length} downloads awaiting approval</Link></Alert
                      >{/if}
                    <Heading level={2} size="lg">Recent artifacts</Heading>
                  {:else if page === "artifacts"}
                    <Inline
                      ><SearchField
                        label="Search"
                        bind:value={query}
                        onkeydown={(e) => {
                          if (e.key === "Enter") void run(load);
                        }}
                      />
                      <Select
                        label="Sort by"
                        bind:value={sort}
                        options={[
                          { value: "updated", label: "Updated" },
                          { value: "size", label: "Size" },
                          { value: "name", label: "Name" },
                        ]}
                      />
                      <Checkbox label="Include archived" bind:checked={archived} /><Button
                        variant="secondary"
                        onclick={() => run(load)}>Apply</Button
                      ></Inline
                    >
                    {#if project}<Link href="/artifacts">Clear project filter · {project}</Link>{/if}
                    {#if checked.length}<Button
                        variant="secondary"
                        onclick={() =>
                          run(async () => {
                            for (const id of checked) await api("archive", { artifact: id });
                            checked = [];
                            await load();
                          })}>Archive selected ({checked.length})</Button
                      >{/if}
                  {/if}
                  {#if !rows.length}<EmptyState
                      title={projects.length ? "No matching items" : "Create your first project"}
                    />{#if !projects.length && page !== "projects"}<Link href="/projects">Open projects</Link
                      >{/if}
                  {:else}
                    <Table label="Catalog" density="dense"
                      ><thead
                        ><tr
                          >{#each ["Name", "Project", "Version", "Size", "Updated"] as h}<th scope="col"
                              >{h}</th
                            >{/each}</tr
                        ></thead
                      >
                      <tbody
                        >{#each sorted.slice(0, page === "overview" ? 12 : sorted.length) as row}
                          <tr
                            ><td
                              ><Inline>
                                {#if page === "artifacts" && row.kind === "artifact"}<Checkbox
                                    aria-label={"Select " + row.id}
                                    checked={checked.includes(row.id)}
                                    onchange={() =>
                                      (checked = checked.includes(row.id)
                                        ? checked.filter((k) => k !== row.id)
                                        : [...checked, row.id])}
                                  />{/if}
                                <Link
                                  href={row.kind === "project"
                                    ? "/artifacts?project=" + row.id
                                    : url(row.artifact || row.id)}>{row.meta?.title || row.id}</Link
                                >
                                {#if row.archived}<Badge>Archived</Badge>{/if}
                              </Inline><Text tone="muted">{row.id}</Text></td
                            ><td>{row.project}</td>
                            <td>{row.number || row.latest || "—"}</td><td
                              >{row.size != null ? formatBytes(row.size) : "—"}</td
                            ><td
                              >{date(row.updated || row.completed || row.created)}
                              {#if row.kind === "project"}<Button
                                  variant="secondary"
                                  onclick={() =>
                                    edit("Edit project", {
                                      ...row.meta,
                                      project: row.id,
                                      archived: !!row.archived,
                                    })}>Edit</Button
                                >{/if}</td
                            ></tr
                          >
                        {/each}</tbody
                      ></Table
                    >
                  {/if}
                {:else if page === "activity"}
                  <Timeline
                    items={rows.map((r) => ({
                      id: r.id,
                      title: r.action + " " + r.target,
                      body: r.actor,
                      time: date(r.time),
                    }))}
                  />
                {:else if page === "storage"}
                  <DescriptionList items={fields(info)} /><Button
                    loading={busy}
                    onclick={() => change("sync")}>Rebuild index</Button
                  >
                {:else}
                  {#if !rows.length}<EmptyState title="No items" />{/if}
                  {#each rows as r}
                    <section class="record">
                      <Stack>
                        <Inline
                          ><strong>{r.artifact || r.name || r.id}</strong>
                          <Badge
                            >{r.revoked
                              ? "Revoked"
                              : r.status || r.kind || (r.active ? "Active" : "Paused")}</Badge
                          ></Inline
                        >
                        <Text tone="muted">{r.id}</Text>
                        {#if page === "approvals"}
                          <Text>{r.connector} · {r.reason} · expires {date(r.expires)}</Text>
                          <Text>Version {r.version}</Text>
                          {#each r.files as f}<Text>{f.path} · {formatBytes(f.size)}</Text>{/each}
                          {#if pending.includes(r)}
                            <Inline
                              ><Button disabled={busy} onclick={() => change("approve", { id: r.id })}
                                >Allow once</Button
                              ><Button variant="secondary" onclick={() => change("deny", { id: r.id })}
                                >Deny</Button
                              ></Inline
                            >
                          {/if}
                        {:else if page === "connections"}
                          <Inline>
                            {#if r.kind === "mcp" && !r.revoked}<Button
                                variant="secondary"
                                onclick={() => edit("Access", r)}>Edit access</Button
                              >{/if}
                            {#if !r.revoked && r.id !== me.id}<Button
                                variant="secondary"
                                onclick={() => change("revoke_connection", { id: r.id })}>Revoke</Button
                              >{/if}
                          </Inline>
                        {:else if page === "shares"}
                          <Text
                            >{r.version} · {r.path || "All files"} · {r.expires
                              ? date(r.expires)
                              : "No expiry"}</Text
                          >
                          {#if !r.revoked}
                            <Inline
                              ><Button
                                variant="secondary"
                                onclick={() => change("revoke_share", { id: r.id })}>Revoke</Button
                              >
                              {#if !r.active && r.version === "latest"}<Button
                                  onclick={() =>
                                    run(async () => {
                                      const v = await api("get_version", { artifact: r.artifact });
                                      edit("Publish version", { id: r.id, version: v.id, manifest: v });
                                    })}>Review version</Button
                                >{/if}</Inline
                            >
                          {/if}
                        {:else if page === "transfers"}
                          <Text>{r.direction} · {r.storage}</Text>
                          {#if r.status === "uploading" && r.files}<Progress
                              aria-label="Upload progress"
                              value={(100 *
                                r.files.reduce(
                                  (n: number, f: Row) =>
                                    n +
                                    (f.done
                                      ? f.size
                                      : Math.min(f.size, Object.keys(f.parts || {}).length * f.part_size)),
                                  0,
                                )) /
                                Math.max(
                                  1,
                                  r.files.reduce((n: number, f: Row) => n + f.size, 0),
                                )}
                            />{/if}
                          {#if ["pending", "uploading"].includes(r.status)}
                            <Inline
                              >{#if r.actor === me.id && r.storage.startsWith("files")}<Button
                                  variant="secondary"
                                  onclick={() => edit("Upload", { resume: r.id })}>Resume</Button
                                >{/if}
                              <Button variant="secondary" onclick={() => change("abort_upload", { id: r.id })}
                                >Cancel</Button
                              ></Inline
                            >
                          {/if}
                        {/if}
                        <details>
                          <summary>Details</summary>
                          <pre>{pretty(r)}</pre>
                        </details>
                      </Stack>
                    </section>
                  {/each}
                {/if}
              </Stack></Section
            ></Container
          >
        </main>
      </div>
      <Dialog
        title={modal || "Details"}
        open={!!modal}
        onOpenChange={(v) => {
          if (!v) modal = "";
        }}
      >
        <Stack>
          {#if error}<Alert tone="danger">{error}</Alert>{/if}
          {#if modal === "Access"}<Policy {projects} bind:policy />
          {:else if modal === "Public link"}<Text>Save this link now. Only its hash is stored.</Text><code
              >{draft.url}</code
            ><CopyButton value={draft.url} />
          {:else if modal === "Publish version"}<Alert tone="warning"
              >Make this version available to anyone with the link?</Alert
            >
            <pre>{pretty(draft.manifest)}</pre>
          {:else if modal === "Preview"}<strong>{draft.path}</strong>{#if picture}<img
                src={picture}
                alt={draft.path}
              />{:else}<pre>{preview}</pre>{/if}
          {:else if modal}
            {#if !draft.resume}
              {#if modal === "New project"}<TextField label="Project slug" bind:value={draft.project} />{/if}
              {#if modal === "Upload"}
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
                <Select
                  label="Storage"
                  options={[
                    { value: "files", label: "Files" },
                    { value: "files-dedup", label: "Reuse unchanged files" },
                  ]}
                  bind:value={draft.storage}
                />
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
                    ...(ver?.files || []).map((f: Row) => ({ label: f.path, value: f.path })),
                  ]}
                />
                <Checkbox label="Follow the latest version" bind:checked={draft.latest} />
                <TextField label="Expires (optional)" type="datetime-local" bind:value={draft.until} />
              {:else}<TagsInput label="Tags" bind:value={draft.tags} />{/if}
            {/if}
            {#if modal === "Upload"}<FileUpload label="Files" multiple bind:files />{#if busy}<Progress
                  aria-label="Uploading"
                  value={progress}
                />{/if}{/if}
          {/if}
          {#if modal && !["Public link", "Preview"].includes(modal)}<Button loading={busy} onclick={submit}
              >{modal === "Share" ? "Create public link" : modal === "Upload" ? "Upload" : "Save"}</Button
            >{/if}
        </Stack>
      </Dialog>
    </AppShell></ToastProvider
  ></ThemeProvider
>

<style>
  .layout {
    display: grid;
    grid-template-columns: 16rem minmax(0, 1fr);
    flex: 1;
  }
  main {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--cf-space-3);
  }
  .stats {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(8rem, 1fr));
    gap: var(--cf-space-4);
  }
  .record {
    border-top: 1px solid var(--cf-color-border);
    padding-block: var(--cf-space-4);
  }
  pre {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    max-height: 50vh;
    overflow: auto;
  }
  img {
    max-width: 100%;
  }
  @media (max-width: 47.99rem) {
    .layout {
      display: block;
      padding: var(--cf-space-3);
    }
  }
</style>
