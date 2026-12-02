// Runs the shared Rust fixtures against the exact, local OpenCode policy module.
// No installation or network request is needed; its runtime imports are pure.
import { createHash } from "node:crypto"
import { readFileSync } from "node:fs"
import { resolve } from "node:path"
import { pathToFileURL } from "node:url"
import { execFileSync } from "node:child_process"

const root = resolve(import.meta.dir, "..")
const upstream = resolve(root, process.argv[2] ?? "../opencode")
const fixtures = JSON.parse(readFileSync(resolve(root, "crates/sovra-core/tests/fixtures/opencode-permissions.json"), "utf8"))
const commit = execFileSync("git", ["-C", upstream, "rev-parse", "HEAD"], { encoding: "utf8" }).trim()
if (commit !== fixtures.upstream_commit) throw new Error(`Expected upstream ${fixtures.upstream_commit}, found ${commit}`)
for (const [file, expected] of Object.entries(fixtures.source_hashes)) {
  const actual = createHash("sha256").update(readFileSync(resolve(upstream, file))).digest("hex")
  if (actual !== expected) throw new Error(`Upstream source changed: ${file}; review and regenerate the fixtures`)
}
const policy = await import(pathToFileURL(resolve(upstream, "packages/core/src/permission/policy.ts")).href)
const original = Object.getOwnPropertyDescriptor(process, "platform")!
const platforms = { linux: "linux", macos: "darwin", windows: "win32" }
try {
  for (const fixture of fixtures.cases) {
    Object.defineProperty(process, "platform", { ...original, value: platforms[fixture.os] })
    const combined = policy.fallback(policy.fromRules(fixture.rules), policy.fromRules(fixture.approvals))
    const actual = policy.evaluate(combined, fixture.action, fixture.resource).effect
    if (actual !== fixture.expected) throw new Error(`${fixture.name}: expected ${fixture.expected}, got ${actual}`)
  }
} finally {
  Object.defineProperty(process, "platform", original)
}
console.log(`${fixtures.cases.length} permission fixtures match OpenCode ${commit}; Bun ${Bun.version}`)
