import { describe, it, expect } from 'vitest'

interface Position {
  unit_id: string
  ts_unix_ms: number
  lat: number
  lon: number
}

describe('SSE parser', () => {
  it('should parse Position JSON', () => {
    const json = '{"unit_id":"UAV-01","ts_unix_ms":1234567890,"lat":60.4518,"lon":22.2666,"alt_m":100.0,"speed_mps":10.0,"heading_deg":45.0}'
    const pos: Position = JSON.parse(json)

    expect(pos.unit_id).toBe('UAV-01')
    expect(pos.lat).toBe(60.4518)
    expect(pos.lon).toBe(22.2666)
  })
})