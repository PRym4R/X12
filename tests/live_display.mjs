// Host-side Draft 0.2 application. Pass the guest project path then SSH options and destination.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createInterface } from 'node:readline';

const [dir, ...ssh] = process.argv.slice(2);
assert(/^\/[a-zA-Z0-9_./-]+$/.test(dir) && ssh.length, 'Expected absolute guest directory and SSH destination');
const children = new Set();
function launch(path = '') {
    const child = spawn('ssh', ['-T', '-o', 'BatchMode=yes', '-o', 'StrictHostKeyChecking=yes',
        '-o', 'ControlPath=none', ...ssh, 'cd ' + dir + ' && python3 tests/live_display.py ' + path],
        { stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true });
    children.add(child);
    child.once('exit', () => children.delete(child));
    return child;
}

function words(values) {
    const bytes = Buffer.alloc(values.length * 4);
    values.forEach((value, index) => bytes.writeUInt32BE(value, index * 4));
    return bytes;
}

class Remote {
    constructor(path) {
        this.child = launch(path);
        this.source = this.child.stdout[Symbol.asyncIterator]();
        this.pending = Buffer.alloc(0);
        this.seq = 0n;
    }
    async take(size) {
        while (this.pending.length < size) {
            const chunk = await this.source.next();
            assert(!chunk.done, 'Unexpected tunnel EOF');
            this.pending = Buffer.concat([this.pending, chunk.value]);
        }
        const out = this.pending.subarray(0, size);
        this.pending = this.pending.subarray(size);
        return out;
    }
    async receive(kind, op) {
        if (process.env.X12_TRACE) console.error("waiting", this.seq, kind, op);
        const h = await this.take(28);
        assert.equal(h.readUInt32BE(), 0x58313201);
        const n = h.readUInt32BE(4);
        assert(n >= 28 && n <= 65536 && n % 4 === 0);
        assert.equal(h[8], kind);
        assert.equal(h[9], kind === 3 ? 1 : 0);
        assert.equal(h.readUInt16BE(10), op);
        assert.equal(h.readBigUInt64BE(12), this.seq);
        const body = await this.take(n - 28);
        return Array.from({length: body.length / 4}, (_, i) => body.readUInt32BE(i * 4));
    }
    async call(op, args = [], expected = [], error = false, tail = Buffer.alloc(0)) {
        const body = Buffer.concat([words(args), tail]);
        const h = Buffer.alloc(28);
        h.writeUInt32BE(0x58313201);
        h.writeUInt32BE(28 + body.length, 4);
        h.writeUInt16BE(op, 10);
        h.writeBigUInt64BE(++this.seq, 12);
        this.child.stdin.write(Buffer.concat([h, body]));
        const result = await this.receive(error ? 2 : 1, op);
        if (expected !== null) assert.deepEqual(result, expected);
        return result;
    }
    async setup() {
        const [id, ...limits] = await this.call(0, [0, 2, 10, 0], null);
        assert.deepEqual(limits, [0, 2, 65536, 1024, 1, 12, 10]);
        return id;
    }
}

const cleanup = () => { for (const child of children) child.kill('SIGKILL'); };
const timer = setTimeout(() => { console.error('Live test timed out'); cleanup(); process.exit(1); }, 45000);
try {
    const control = launch();
    const lines = createInterface({input: control.stdout})[Symbol.asyncIterator]();
    async function advance(expected, message = 'next') {
        control.stdin.write(message + '\n');
        assert.equal((await lines.next()).value, expected);
    }
    const [path, localId] = (await lines.next()).value.split(' ');
    assert(/^\/tmp\/[\w.-]+\/session\/display\.sock$/.test(path));
    const remote = new Remote(path);
    const id = await remote.setup();
    assert.notEqual(id, Number(localId));
    await remote.call(2, [1, 64, 48]);
    await remote.call(3, [1, 0, 0, 64, 48, 0x123456]);
    await remote.call(3, [1, 63, 47, 2, 1, 0], [2], true);
    await remote.call(4, [1, 63, 47], [0x123456]);
    await remote.call(13, [1, 5, 7, 1, 1], [], false, Buffer.from([0xab, 0xcd, 0xef]));
    await remote.call(7, [1, 40, 10, 64, 48]);
    await remote.call(8, [1, 1]);
    await remote.call(11, [1, 7]);
    await remote.call(10, [40, 10, 1, 1], [0x123456]);
    await remote.call(10, [45, 17, 1, 1], [0xabcdef]);
    await remote.call(10, [15, 17, 1, 1], [0]);
    await advance('resize');
    assert.deepEqual(await remote.receive(3, 1), [1, 5, 7]);
    assert.deepEqual(await remote.receive(3, 2), [1, 57, 1]);
    assert.deepEqual(await remote.receive(3, 3), [1, 96, 68]);
    console.log('PASS: shared display, private pixels, RGB upload, matching errors and routed input');
    const exit = once(remote.child, 'exit');
    assert(remote.child.kill('SIGKILL'));
    await exit;
    await advance('local-ok', String(id));
    console.log('PASS: SSH interrupted during resize, local click, key, Present and Sync survived');
    const fresh = new Remote(path);
    const newId = await fresh.setup();
    assert(newId !== id && newId !== Number(localId));
    await fresh.call(4, [1, 0, 0], [4], true);
    await fresh.call(10, [45, 17, 1, 1], [0]);
    await fresh.call(1);
    fresh.child.stdin.end();
    await advance('done');
    assert.deepEqual(await once(control, 'close'), [0, null]);
    console.log('PASS: reconnect has a new namespace with no inherited image or local pixels');
} finally {
    clearTimeout(timer);
    cleanup();
}
