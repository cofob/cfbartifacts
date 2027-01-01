<script lang="ts">
  import { Stack, Card, Checkbox, Select, Button, Text } from "@cofob2/design-system-svelte";
  import type { Row } from "./api";
  let { projects, policy = $bindable() }: { projects: Row[]; policy: Row } = $props();
  const presets: Row = {
    Inbox: { upload: true, download: "deny" },
    Catalog: { catalog: true, download: "deny" },
    Contributor: { catalog: true, upload: true, download: "ask" },
    Reader: { catalog: true, download: "allow" },
    Maintainer: { catalog: true, upload: true, metadata: true, organize: true, download: "allow" },
  };
  const rights: Row = {
    catalog: "Catalog",
    upload: "Upload",
    metadata: "Edit metadata",
    organize: "Archive",
    projects: "Manage projects",
    encryption_info: "Key locations",
    direct_transfer: "Direct transfer",
  };
  let project = $state(""),
    profile = $state("Contributor");
  let choices = $derived(
    [
      ...projects.map((p) => ({ label: p.id, value: p.id })),
      { label: "All current and future projects", value: "*" },
    ].filter((p) => !policy[p.value]),
  );
</script>

<Stack>
  <Text tone="muted">Project rules override the all-projects rule. Downloads include previews and text.</Text>
  {#each Object.keys(policy) as p (p)}
    <Card as="section" padding="sm">
      <div class="rule">
        <div class="head">
          <strong>{p === "*" ? "All current and future projects" : p}</strong><Button
            variant="ghost"
            size="sm"
            onclick={() => delete policy[p]}>Remove rule</Button
          >
        </div>
        <div class="rights">
          {#each Object.keys(rights) as k}<Checkbox
              label={rights[k]}
              checked={!!policy[p][k]}
              onchange={() => (policy[p][k] = !policy[p][k])}
            />{/each}
        </div>
        <Select
          label="Download"
          options={[
            { value: "deny", label: "Deny" },
            { value: "ask", label: "Ask every time" },
            { value: "allow", label: "Allow" },
          ]}
          bind:value={() => policy[p].download || "deny", (v) => (policy[p].download = v)}
        />
      </div>
    </Card>
  {/each}
  {#if choices.length}
    <div class="add">
      <Select
        label="Project"
        options={[{ label: "Choose project", value: "" }, ...choices]}
        bind:value={project}
      />
      <Select
        label="Start with"
        options={Object.keys(presets).map((p) => ({ value: p, label: p }))}
        bind:value={profile}
      />
      <Button
        variant="secondary"
        disabled={!project}
        onclick={() => {
          policy[project] = { ...presets[profile] };
          project = "";
        }}>Add rule</Button
      >
    </div>
  {/if}
</Stack>

<style>
  .rule {
    display: grid;
    gap: var(--cf-space-3);
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--cf-space-3);
    overflow-wrap: anywhere;
  }
  .rights {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(10rem, 1fr));
    gap: var(--cf-space-2);
  }
  .add {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(10rem, 1fr));
    align-items: end;
    gap: var(--cf-space-3);
  }
</style>
