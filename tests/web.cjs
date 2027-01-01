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
    await page.getByRole("button", { name: "Preview" }).first().click();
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
