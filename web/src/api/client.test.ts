import { afterEach, describe, expect, it, vi } from 'vitest';
import { ApiError, api, loginRedirectUrl, request, resetClient, setTransport, setUnauthorizedHandler } from './client';
import { bodyOf, recordFetch } from '../test/transport';

function jsonResponse(status: number, body: unknown): Response {
  return new Response(body === undefined ? null : JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

afterEach(() => resetClient());

describe('api client', () => {
  it('sends cookies, JSON body and builds query strings without undefined values', async () => {
    const fetchStub = recordFetch(async () => jsonResponse(202, { id: 9 }));
    setTransport(fetchStub.fetch);
    await request('POST', '/api/devices/1/commands', {
      body: { type: 'engine_cut', params: { confirm: true } },
      query: { a: 'x y', b: undefined, c: 3 },
    });
    expect(fetchStub.calls).toHaveLength(1);
    const { url, init } = fetchStub.calls[0]!;
    expect(url).toBe('/api/devices/1/commands?a=x+y&c=3');
    expect(init.method).toBe('POST');
    expect(init.credentials).toBe('include');
    expect(new Headers(init.headers).get('Content-Type')).toBe('application/json');
    expect(JSON.parse(String(init.body))).toEqual({ type: 'engine_cut', params: { confirm: true } });
  });

  it('parses the {"error":{code,message}} shape into a typed ApiError', async () => {
    setTransport(async () => jsonResponse(409, { error: { code: 'speed_too_high', message: 'Too fast' } }));
    const err = await api.sendCommand(1, { type: 'engine_cut', params: { confirm: true } }).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(err).toMatchObject({ status: 409, code: 'speed_too_high', message: 'Too fast', details: {} });
  });

  it('keeps the optional details object of the error', async () => {
    setTransport(async () =>
      jsonResponse(409, { error: { code: 'speed_too_high', message: 'Too fast', details: { speed_kmh: 37, limit_kmh: 20 } } }),
    );
    const err = await request('POST', '/api/devices/1/commands').catch((e: unknown) => e);
    expect(err).toMatchObject({ status: 409, code: 'speed_too_high', details: { speed_kmh: 37, limit_kmh: 20 } });
    setTransport(async () => jsonResponse(422, { error: { code: 'validation_failed', message: 'x', details: { field: 'name' } } }));
    const v = await request('POST', '/api/devices').catch((e: unknown) => e);
    expect(v).toMatchObject({ status: 422, code: 'validation_failed', details: { field: 'name' } });
    setTransport(async () => jsonResponse(422, { error: { code: 'validation_failed', message: 'x', details: 'bad' } }));
    expect(await request('POST', '/api/devices').catch((e: unknown) => e)).toMatchObject({ details: {} });
  });

  it('omits "to" for open-ended event lists', async () => {
    const fetchStub = recordFetch(async () => jsonResponse(200, []));
    setTransport(fetchStub.fetch);
    await api.events({ from: '2026-12-11T00:00:00Z', device_id: 2 });
    expect(fetchStub.calls[0]!.url).toBe('/api/events?from=2026-12-11T00%3A00%3A00Z&device_id=2');
  });

  it('unsubscribes push with DELETE /api/push/subscribe {endpoint}', async () => {
    const fetchStub = recordFetch(async () => new Response(null, { status: 204 }));
    setTransport(fetchStub.fetch);
    await api.pushUnsubscribe({ endpoint: 'https://push.example/abc' });
    const { url, init } = fetchStub.calls[0]!;
    expect(url).toBe('/api/push/subscribe');
    expect(init.method).toBe('DELETE');
    expect(JSON.parse(String(init.body))).toEqual({ endpoint: 'https://push.example/abc' });
  });

  it('accepts an error body without message', async () => {
    setTransport(async () => jsonResponse(409, { error: { code: 'speed_too_high' } }));
    const err = await request('GET', '/api/x').catch((e: unknown) => e);
    expect(err).toMatchObject({ status: 409, code: 'speed_too_high', message: '' });
  });

  it('falls back to http_<status> when the body is not the error shape', async () => {
    setTransport(async () => new Response('<html>bad gateway</html>', { status: 502, statusText: 'Bad Gateway' }));
    const err = await request('GET', '/api/devices').catch((e: unknown) => e);
    expect(err).toMatchObject({ status: 502, code: 'http_502' });
  });

  it('maps network failures to network_error', async () => {
    setTransport(async () => {
      throw new TypeError('Failed to fetch');
    });
    const err = await request('GET', '/api/devices').catch((e: unknown) => e);
    expect(err).toMatchObject({ status: 0, code: 'network_error' });
  });

  it('returns undefined for 204', async () => {
    setTransport(async () => new Response(null, { status: 204 }));
    await expect(api.deleteDevice(3)).resolves.toBeUndefined();
  });

  it('redirects to login on 401 for authenticated endpoints', async () => {
    const onUnauthorized = vi.fn();
    setUnauthorizedHandler(onUnauthorized);
    setTransport(async () => jsonResponse(401, { error: { code: 'unauthorized', message: 'Login required' } }));
    const err = await api.devices().catch((e: unknown) => e);
    expect(onUnauthorized).toHaveBeenCalledTimes(1);
    expect(err).toMatchObject({ status: 401, code: 'unauthorized' });
  });

  it('logs in with {"email", "password"} and creates users with an email', async () => {
    const fetchStub = recordFetch(async () => jsonResponse(200, { id: 1, email: 'ana@example.com', role: 'operator', created_at: '2026-12-01T00:00:00Z' }));
    setTransport(fetchStub.fetch);
    const user = await api.login('ana@example.com', 'clave-segura');
    expect(user.email).toBe('ana@example.com');
    await api.createUser({ email: 'beto@example.com', password: '12345678', role: 'viewer' });
    expect(fetchStub.calls.map((c) => [c.init.method, c.url])).toEqual([
      ['POST', '/api/auth/login'],
      ['POST', '/api/users'],
    ]);
    expect(bodyOf(fetchStub.calls[0])).toEqual({ email: 'ana@example.com', password: 'clave-segura' });
    expect(bodyOf(fetchStub.calls[1])).toEqual({ email: 'beto@example.com', password: '12345678', role: 'viewer' });
  });

  it('does not redirect when the login itself answers 401', async () => {
    const onUnauthorized = vi.fn();
    setUnauthorizedHandler(onUnauthorized);
    setTransport(async () => jsonResponse(401, { error: { code: 'invalid_credentials', message: 'Bad' } }));
    const err = await api.login('admin@example.com', 'nope').catch((e: unknown) => e);
    expect(onUnauthorized).not.toHaveBeenCalled();
    expect(err).toMatchObject({ status: 401, code: 'invalid_credentials' });
  });

  it('builds the login redirect URL and skips it on the login page', () => {
    expect(loginRedirectUrl('/vehicles/3', '?tab=cmd')).toBe('/login?next=%2Fvehicles%2F3%3Ftab%3Dcmd');
    expect(loginRedirectUrl('/', '')).toBe('/login');
    expect(loginRedirectUrl('/login', '?next=%2F')).toBeNull();
  });

  it('builds report URLs with the format', () => {
    expect(
      api.reportUrl('trips', { from: '2026-12-01T00:00:00Z', to: '2026-12-02T00:00:00Z', device_id: 2 }, 'csv'),
    ).toBe('/api/reports/trips?from=2026-12-01T00%3A00%3A00Z&to=2026-12-02T00%3A00%3A00Z&device_id=2&format=csv');
  });
});
