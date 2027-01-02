// Time the wasm32-unknown-unknown build of benches/speed.rs without an imported clock. Run from the workspace root.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { performance } from "node:perf_hooks";

function findWasm(dir = "target/wasm32-unknown-unknown/release") {
    const candidates = [];
    const walk = (here) => {
        for (const entry of readdirSync(here, { withFileTypes: true })) {
            const full = join(here, entry.name);
            if (entry.isDirectory()) {
                walk(full);
            } else if (entry.name.startsWith("speed-") && entry.name.endsWith(".wasm")) {
                candidates.push({ full, mtime: statSync(full).mtimeMs });
            }
        }
    };
    walk(dir);
    candidates.sort((a, b) => b.mtime - a.mtime);
    if (candidates.length === 0) {
        throw new Error(`no speed-*.wasm found under ${dir}`);
    }
    return candidates[0].full;
}

const path = process.argv[2] ?? findWasm();
const bytes = readFileSync(path);
const { instance } = await WebAssembly.instantiate(bytes);

function time(calls) {
    const start = performance.now();
    for (let i = 0; i < calls; i++) instance.exports.main();
    // Each call runs 10 iterations of the selected case or of the whole suite.
    return (performance.now() - start) * 1e6 / (calls * 10);
}

time(2);
const calls = Math.max(1, Math.ceil(60000 / time(2)));
const samples = Array.from({ length: 7 }, () => time(calls)).sort((a, b) => a - b);
console.log(`${samples[3].toFixed(1)} ns/iteration, ${bytes.length} bytes`);
