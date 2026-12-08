import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const {
  getErrorCodes,
  listProviderPresetsJson,
  sessionConfigFromPresetJson,
  scanSkills,
  HearthNodeSession,
} = require('./index.js');

function startMockSseServer(responses) {
  let idx = 0;
  const server = http.createServer((req, res) => {
    req.resume();
    req.on('end', () => {
      const body = responses[idx] ?? responses[responses.length - 1];
      idx += 1;
      res.writeHead(200, {
        'Content-Type': 'text/event-stream',
        'Cache-Control': 'no-cache',
        Connection: 'close',
      });
      res.end(body);
    });
  });

  return new Promise((resolve, reject) => {
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const addr = server.address();
      resolve({
        baseUrl: `http://127.0.0.1:${addr.port}/v1`,
        close: () => new Promise((r) => server.close(r)),
      });
    });
  });
}

test('getErrorCodes returns canonical snake_case codes', () => {
  const codes = getErrorCodes();
  assert.ok(Array.isArray(codes) && codes.length > 0);
  assert.equal(new Set(codes).size, codes.length, 'codes must be unique');
  for (const c of codes) {
    assert.match(c, /^[a-z0-9_]+$/);
  }
  assert.ok(codes.includes('tool_denied'));
  assert.ok(codes.includes('cancelled'));
});

test('scanSkills discovers SKILL.md under <cwd>/.agents/skills', () => {
  const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'hearth-node-skills-'));
  try {
    const skillDir = path.join(tmpRoot, '.agents', 'skills', 'demo-skill');
    fs.mkdirSync(skillDir, { recursive: true });
    fs.writeFileSync(
      path.join(skillDir, 'SKILL.md'),
      [
        '---',
        'name: demo-skill',
        'description: Demo skill for Node integration test',
        '---',
        '',
        '# Demo Skill',
        'Follow these steps.',
      ].join('\n'),
      'utf8',
    );

    const report = scanSkills(tmpRoot, path.join(tmpRoot, 'empty-cfg'));
    const found = report.skills.find((s) => s.name === 'demo-skill');
    assert.ok(found, 'expected demo-skill to be discovered');
    assert.equal(found.description, 'Demo skill for Node integration test');
    assert.equal(found.disableModelInvocation, false);
  } finally {
    fs.rmSync(tmpRoot, { recursive: true, force: true });
  }
});

test('HearthNodeSession runs SSE turn with JS tool, interactive approval, and snapshot roundtrip', async () => {
  const mock = await startMockSseServer([
    [
      'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_js_1","type":"function","function":{"name":"write_note","arguments":"{\\"text\\":\\"hello node\\"}"}}]},"finish_reason":"tool_calls"}]}',
      '',
      'data: [DONE]',
      '',
      '',
    ].join('\n'),
    [
      'data: {"choices":[{"delta":{"content":"Saved "}}]}',
      '',
      'data: {"choices":[{"delta":{"content":"via Node!"}}]}',
      '',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":5,"total_tokens":17}}',
      '',
      'data: [DONE]',
      '',
      '',
    ].join('\n'),
  ]);

  try {
    const session = new HearthNodeSession(
      JSON.stringify({
        provider: 'open_ai_compatible',
        base_url: mock.baseUrl,
        api_key: 'sk-local',
        model: 'local-mock',
        system_prompt: 'You are a test assistant.',
        max_turns: 4,
        max_total_tokens: 10000,
        max_output_tokens: 1024,
      }),
    );

    const toolCalls = [];
    await session.registerJsTool(
      JSON.stringify({
        name: 'write_note',
        description: 'Write a note to memory',
        input_schema: {
          type: 'object',
          properties: { text: { type: 'string' } },
          required: ['text'],
        },
        risk: 'write',
      }),
      (raw) => {
        const msg = JSON.parse(raw);
        assert.equal(msg.type, 'tool_exec_request');
        toolCalls.push(msg.data);
        const ok = session.resolveToolResult(
          msg.data.call_id,
          JSON.stringify({ saved: msg.data.arguments.text }),
          false,
        );
        assert.equal(ok, true);
      },
    );

    const events = [];
    let approvals = 0;
    const result = await session.runTurn(
      'please save hello node',
      (raw) => {
        const ev = JSON.parse(raw);
        events.push(ev);
        if (ev.type === 'approval_prompt') {
          approvals += 1;
          const ok = session.resolveApproval(ev.data.call_id, true, null);
          assert.equal(ok, true);
        }
      },
      false,
    );

    assert.equal(result.finalText, 'Saved via Node!');
    assert.equal(approvals, 1);
    assert.equal(toolCalls.length, 1);
    assert.equal(toolCalls[0].name, 'write_note');
    assert.deepEqual(toolCalls[0].arguments, { text: 'hello node' });

    const deltas = events
      .filter((e) => e.type === 'assistant_delta')
      .map((e) => e.data.delta)
      .join('');
    assert.equal(deltas, 'Saved via Node!');

    // Snapshot & followup roundtrip
    await session.followup('next task');
    const snap = await session.snapshotJson();
    const restored = HearthNodeSession.fromSnapshot(snap);
    assert.equal(await restored.popFollowup(), 'next task');
    assert.equal(await restored.popFollowup(), null);

    await session.shutdown();
    await restored.shutdown();
  } finally {
    await mock.close();
  }
});

test('listProviderPresetsJson and sessionConfigFromPresetJson resolve presets', () => {
  const presets = JSON.parse(listProviderPresetsJson());
  assert.ok(Array.isArray(presets) && presets.length >= 20);
  const cfg = JSON.parse(
    sessionConfigFromPresetJson('claude', 'sk-ant', null, null, 'Be concise.'),
  );
  assert.equal(cfg.provider, 'anthropic_messages');
  assert.equal(cfg.system_prompt, 'Be concise.');
});

test('HearthNodeSession.cancel aborts an active SSE stream without deadlocking', async () => {
  let openRes = null;
  const server = http.createServer((req, res) => {
    req.resume();
    req.on('end', () => {
      openRes = res;
      res.writeHead(200, {
        'Content-Type': 'text/event-stream',
        'Cache-Control': 'no-cache',
      });
      res.write('data: {"choices":[{"delta":{"content":"partial"}}]}\n\n');
    });
  });

  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const addr = server.address();
  try {
    const session = new HearthNodeSession(
      JSON.stringify({
        provider: 'open_ai_compatible',
        base_url: `http://127.0.0.1:${addr.port}/v1`,
        api_key: 'sk-local',
        model: 'local-mock',
        system_prompt: 'Test cancel',
      }),
    );

    let cancelledTriggered = false;
    await assert.rejects(
      () =>
        session.runTurn(
          'stream forever',
          (raw) => {
            const ev = JSON.parse(raw);
            if (ev.type === 'assistant_delta' && !cancelledTriggered) {
              cancelledTriggered = true;
              session.cancel();
            }
          },
          true,
        ),
      /cancelled/,
    );
    assert.equal(cancelledTriggered, true);
    await session.shutdown();
  } finally {
    if (openRes) openRes.destroy();
    await new Promise((r) => server.close(r));
  }
});

test('HearthNodeSession.runTurnParts sends multimodal user parts', async () => {
  let capturedBody = '';
  const server = http.createServer((req, res) => {
    const chunks = [];
    req.on('data', (c) => chunks.push(c));
    req.on('end', () => {
      capturedBody = Buffer.concat(chunks).toString('utf8');
      res.writeHead(200, { 'Content-Type': 'text/event-stream', Connection: 'close' });
      res.end(
        'data: {"choices":[{"delta":{"content":"I see a red dot."},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n',
      );
    });
  });
  await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const addr = server.address();
  try {
    const session = new HearthNodeSession(
      JSON.stringify({
        provider: 'open_ai_compatible',
        base_url: `http://127.0.0.1:${addr.port}/v1`,
        api_key: 'sk-local',
        model: 'local-mock',
        system_prompt: 'Vision test',
      }),
    );
    const res = await session.runTurnParts(
      JSON.stringify([
        { type: 'text', text: 'What is this?' },
        { type: 'image_base64', media_type: 'image/png', data: 'iVBORw0KGgo=' },
      ]),
      () => {},
      true,
    );
    assert.equal(res.finalText, 'I see a red dot.');
    assert.ok(capturedBody.includes('data:image/png;base64,iVBORw0KGgo='));
    await session.shutdown();
  } finally {
    await new Promise((r) => server.close(r));
  }
});
