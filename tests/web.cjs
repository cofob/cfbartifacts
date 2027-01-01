const { chromium } = require("playwright");
const assert = require("node:assert");
(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM,
    headless: true,
  });
  try {
    const page = await browser.newPage({
      viewport: { width: 1250, height: 800 },
    });
    const errors = [];
    page.on("pageerror", (err) => {
      errors.push(err.message);
      console.log(err.message);
    });
    page.on("console", (msg) => {
      if (msg.type() === "error") console.log(msg.text().slice(0, 200));
    });
    const base = process.env.CFBARTIFACTS_PUBLIC_URL;
    assert(base.startsWith("http://127.0.0.1:"));
    page.setDefaultTimeout(4500);
    await page.goto(base + "/auth/login?return_to=/overview");
    await page.getByText("Stored", { exact: true }).first().waitFor();
    const artifacts = await (await page.request.post(base + "/api/list_artifacts", { data: {} })).json();
    const snap = artifacts.find((a) => a.id.endsWith("/snap")).id;
    const open = (id) => page.goto(base + "/artifacts?artifact=" + encodeURIComponent(id));
    const files = page.getByRole("region", { name: "Archive contents" });
    const button = (name) => page.getByRole("button", { name, exact: true });
    const linkTo = (name) => page.getByRole("link", { name, exact: true });
    const widthCheck = async () => {
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1));
    };
    for (const width of [1250, 390]) {
      await page.setViewportSize({ width, height: 800 });
      await open(snap);
      await files.getByLabel("Select four", { exact: true }).check();
      await linkTo("after").click();
      await button("base").click();
      await page.getByRole("dialog").getByText("unchanged", { exact: true }).waitFor();
      await widthCheck();
      await page.screenshot({ path: "/tmp/preview-" + width + ".png", animations: "disabled" });
      await page.keyboard.press("Escape");
      await files.getByLabel("Select base", { exact: true }).check();
      await widthCheck();
      const event = page.waitForEvent("download");
      await button("Download selected").click();
      const download = await event;
      assert(download.suggestedFilename().endsWith(".zip"));
      assert.strictEqual(await download.failure(), null);
      await page.goBack();
      await linkTo("after").waitFor();
      await page.screenshot({ path: "/tmp/snapshot-" + width + ".png" });
      await files.getByLabel("Filter files").fill("three");
      await files.locator("button.open", { hasText: "three" }).waitFor();
      assert.strictEqual(await files.locator("button.open").count(), 1);
      await widthCheck();
      await open(snap + "-standalone");
      await linkTo("full.tar.zst").click();
      await files.getByRole("button", { name: "one", exact: true }).click();
      await page.getByRole("dialog").getByLabel("File content").getByText("one", { exact: true }).waitFor();
      await page.keyboard.press("Escape");
      await widthCheck();
    }
    console.log("Snapshot, folder navigation, preview and batch download OK");
    for (const width of [1250, 390]) {
      await page.setViewportSize({ width, height: 800 });
      for (const name of [
        "overview",
        "projects",
        "artifacts",
        "approvals",
        "shares",
        "storage",
        "activity",
        "connections",
        "transfers",
        "device",
      ]) {
        await page.goto(base + "/" + name);
        await page.locator("h1").waitFor();
        await page.waitForTimeout(170);
        if (name === "overview")
          await page.screenshot({ path: "/tmp/archive-" + width + ".png" });
        if (name === "projects") {
          await page.getByRole("button", { name: "New project" }).click();
          await page.getByLabel("Project slug").waitFor();
        }
        if (
          name === "connections" &&
          (await page.getByText("Edit access").count())
        ) {
          await page.getByText("Edit access").first().click();
          await page.getByText("Add rule").first().waitFor();
        }
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth - window.innerWidth,
        );
        if (overflow > 1) errors.push(name + " overflow " + overflow);
      }
    }
    await page.setViewportSize({ width: 1250, height: 800 });
    await page.goto(base + "/artifacts");
    await button("Record external").click();
    const external = page.getByRole("dialog");
    await external.getByLabel("Artifact slug").fill("reference");
    await external.getByLabel("Title", { exact: true }).fill("Stored elsewhere");
    await external.getByLabel("Storage location").fill("Cold storage shelf 12");
    await external.getByRole("button", { name: "Save", exact: true }).click();
    await linkTo("Stored elsewhere").first().click();
    await page.getByText("Cold storage shelf 12", { exact: true }).first().waitFor();
    assert.strictEqual(await button("Share").count(), 0);
    await page.goto(base + "/artifacts");
    await page.getByRole("button", { name: "Upload", exact: true }).click();
    const modal = page.getByRole("dialog");
    await modal.getByLabel("Artifact slug").fill("web-check");
    await modal.getByLabel("Title", { exact: true }).fill("Web upload");
    await modal
      .locator('input[type="file"]')
      .setInputFiles({
        name: "check.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("web content"),
      });
    await modal.getByRole("button", { name: "Upload", exact: true }).click();
    await page.getByRole("link", { name: "Web upload" }).first().click();
    await button("check.txt").click();
    await modal.getByText("web content").waitFor();
    await page.keyboard.press("Escape");
    await page
      .getByRole("button", { name: "Share", exact: true })
      .first()
      .click();
    await modal.getByRole("button", { name: "Create public link" }).click();
    await modal.getByText(/Save this link/).waitFor();
    const link = await modal.locator("code").first().innerText();
    assert(link.startsWith(base + "/s/"));
    const publicPage = await browser.newPage();
    await publicPage.goto(link);
    await publicPage
      .getByRole("link", { name: "check.txt" })
      .waitFor({ timeout: 4000 });
    assert.deepStrictEqual(errors, []);
    console.log("Desktop and mobile routes OK");
  } finally {
    await browser.close();
  }
})().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
