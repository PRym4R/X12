// Host-side X12 client. The guest reads the actual scanout independently.
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import assert from "node:assert/strict";

const [flag, dir, ...args] = process.argv.slice(2);
assert.equal(flag, "--disposable-vm");
assert.match(dir, /^\/[\w./-]+$/);
assert(args.length);
function ssh(options) {
    return spawn("ssh", ["-T", "-o", "BatchMode=yes", ...args,
        "cd " + dir + " && python3 tests/kms.py " + options],
        { stdio: ["pipe", "pipe", "inherit"] });
}
const controller = ssh("--disposable-vm --ssh");
const result = new Promise(resolve => controller.on("close", resolve));
let remote, input, seq = 0, pending = Buffer.alloc(0);
async function frame(kind, major, minor, cookie) {
    async function need(n) {
        while (pending.length < n) {
            const part = await input.next();
            assert(!part.done, "unexpected EOF");
            pending = Buffer.concat([pending, part.value]);
        }
    }
    await need(28);
    const n = pending.readUInt32BE(4);
    assert(n >= 28 && n <= 65536);
    assert.equal(pending.readUInt32BE(), 0x58313201);
    assert.deepEqual([pending[8], pending[9], pending.readUInt16BE(10),
        pending.readBigUInt64BE(12)], [kind, major, minor, BigInt(seq)]);
    await need(n);
    if (kind === 3) {
        assert.equal(n, 40);
        assert.deepEqual([28,32,36].map(i => pending.readUInt32BE(i)), [1,1,cookie]);
    }
    pending = pending.subarray(n);
}
async function call(op, ...words) {
    const buf = Buffer.alloc(28 + words.length * 4);
    buf.writeUInt32BE(0x58313201);
    buf.writeUInt32BE(buf.length, 4);
    buf.writeUInt16BE(op, 10);
    buf.writeBigUInt64BE(BigInt(++seq), 12);
    words.forEach((v, i) => buf.writeUInt32BE(v, 28 + i * 4));
    remote.stdin.write(buf);
    await frame(1, 0, op);
}
let passed = false;
try {
    for await (const line of createInterface({input: controller.stdout})) {
        if (line.startsWith("READY ")) {
            const path = line.slice(6);
            assert.match(path, /^\/tmp\/[\w./-]+$/);
            remote = ssh("--relay " + path);
            input = remote.stdout[Symbol.asyncIterator]();
            await call(0, 0, 2, 128 | 512 | 1024, 0);
            await call(2, 1, 32, 32);
            await call(7, 1, 110, 110, 32, 32);
            await call(3, 1, 0, 0, 32, 32, 0xab1200);
            await call(8, 1, 1);
        } else if (line === "START") {
            const samples = [[], [], []];
            for (let i = 1; i <= 100; i++) {
                await call(3, 1, 0, 0, 32, 32, 0xab1200 + i);
                const start = performance.now();
                await call(17, 1, 1, i);
                samples[0].push(performance.now() - start);
                await frame(3, 2, 1, i);
                samples[1].push(performance.now() - start);
                await frame(3, 2, 3, i);
                samples[2].push(performance.now() - start);
            }
            console.log("ms p50 p95 p99");
            samples.forEach((s, i) => {
                s.sort((a,b) => a-b);
                console.log("ssh", ["ack","release","completion"][i],
                    ...[49,94,98].map(j => s[j].toFixed(3)));
            });
        } else if (line === "DROP") {
            remote.kill();
        } else {
            console.log(line);
            if (line.startsWith("PASS: simultaneous")) passed = true;
        }
    }
    assert.equal(await result, 0);
    assert(passed);
} finally {
    remote?.kill();
    controller.stdin.end();
}
