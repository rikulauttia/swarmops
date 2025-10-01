import './App.css';

import {
  useEffect,
  useRef,
  useState,
} from 'react';

import mapboxgl from 'mapbox-gl';

// ✅ read from Vite env that we bake at build-time
mapboxgl.accessToken = import.meta.env.VITE_MAPBOX_TOKEN as string
if (!mapboxgl.accessToken || mapboxgl.accessToken.endsWith('.placeholder')) {
  throw new Error('VITE_MAPBOX_TOKEN is missing. Provide a real Mapbox public token.')
}

interface Position {
  unit_id: string
  ts_unix_ms: number
  lat: number
  lon: number
  alt_m: number
  speed_mps: number
  heading_deg: number
}

interface Unit {
  id: string
  position: Position
  trail: [number, number][]
  marker?: mapboxgl.Marker
}

function App() {
  const mapContainer = useRef<HTMLDivElement>(null)
  const map = useRef<mapboxgl.Map | null>(null)
  const [, setUnits] = useState<Map<string, Unit>>(new Map())
  const [activeCount, setActiveCount] = useState(0)
  const [msgRate, setMsgRate] = useState(0)
  const unitsRef = useRef<Map<string, Unit>>(new Map())
  const msgCountRef = useRef(0)

  useEffect(() => {
    if (map.current || !mapContainer.current) return
    map.current = new mapboxgl.Map({
      container: mapContainer.current,
      style: 'mapbox://styles/mapbox/dark-v11',
      center: [22.2666, 60.4518],
      zoom: 11,
    })

    map.current.on('click', (e) => {
      const { lng, lat } = e.lngLat
      console.log('Map clicked:', { lat, lng })

      const selectedUnit = Array.from(unitsRef.current.values())[0]
      if (selectedUnit) {
        sendTask(selectedUnit.id, 'goto', { lat: lat.toString(), lon: lng.toString() })
      }
    })

    return () => {
      map.current?.remove()
    }
  }, [])

  useEffect(() => {
    const gatewayUrl = import.meta.env.VITE_GATEWAY_URL || 'http://localhost:8080'
    const eventSource = new EventSource(`${gatewayUrl}/sse/position`)

    eventSource.onmessage = (event) => {
      try {
        const position: Position = JSON.parse(event.data)
        msgCountRef.current++

        setUnits((prev) => {
          const newUnits = new Map(prev)
          const existing = newUnits.get(position.unit_id)

          if (existing) {
            const trail = [...existing.trail, [position.lon, position.lat] as [number, number]]
            if (trail.length > 20) trail.shift()

            existing.position = position
            existing.trail = trail

            if (existing.marker && map.current) {
              existing.marker.setLngLat([position.lon, position.lat])
              const el = existing.marker.getElement()
              el.style.transform = `rotate(${position.heading_deg}deg)`
            }
          } else {
            const el = document.createElement('div')
            el.className = 'unit-marker'
            el.innerHTML = '▲'
            el.style.color = '#00ff88'
            el.style.fontSize = '24px'
            el.style.cursor = 'pointer'
            el.title = position.unit_id

            const marker = new mapboxgl.Marker({ element: el, rotationAlignment: 'map' })
              .setLngLat([position.lon, position.lat])
              .addTo(map.current!)

            newUnits.set(position.unit_id, {
              id: position.unit_id,
              position,
              trail: [[position.lon, position.lat]],
              marker,
            })
          }

          unitsRef.current = newUnits
          return newUnits
        })
      } catch (err) {
        console.error('Failed to parse position:', err)
      }
    }

    eventSource.onerror = () => {
      console.error('SSE connection error')
    }

    return () => {
      eventSource.close()
    }
  }, [])

  useEffect(() => {
    const interval = setInterval(() => {
      const now = Date.now()
      const active = Array.from(unitsRef.current.values()).filter(
        (u) => now - u.position.ts_unix_ms < 10000
      ).length
      setActiveCount(active)

      setMsgRate(msgCountRef.current)
      msgCountRef.current = 0
    }, 1000)

    return () => clearInterval(interval)
  }, [])

  const sendTask = async (
    unitId: string,
    type: string,
    params: Record<string, string>
  ) => {
    const gatewayUrl = import.meta.env.VITE_GATEWAY_URL || 'http://localhost:8080';
  
    try {
      const res = await fetch(`${gatewayUrl}/api/task`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        // if your backend expects numbers, send Number(lat/lon) here
        body: JSON.stringify({ unit_id: unitId, type, params }),
      });
  
      // Fail fast on non-2xx
      const ctype = res.headers.get('content-type') || '';
      if (!res.ok) {
        const errBody = ctype.includes('application/json') ? await res.json() : await res.text();
        throw new Error(`Task POST ${res.status}: ${typeof errBody === 'string' ? errBody : JSON.stringify(errBody)}`);
      }
  
      // Only parse JSON when it is JSON and has a body
      if (ctype.includes('application/json')) {
        const data = await res.json();
        console.log('Task response (json):', data);
      } else {
        const text = await res.text(); // handles 204/empty too
        console.log('Task response (text):', text || '(no content)');
      }
    } catch (err) {
      console.error('Failed to send task:', err);
    }
  };

  return (
    <div className="app">
      <div className="hud">
        <h1>AegisMesh</h1>
        <div className="stats">
          <div className="stat">
            <span className="label">Active Units</span>
            <span className="value">{activeCount}</span>
          </div>
          <div className="stat">
            <span className="label">Msgs/sec</span>
            <span className="value">{msgRate}</span>
          </div>
          <a href="http://localhost:3000" target="_blank" className="grafana-link">
            📊 Grafana
          </a>
        </div>
      </div>
      <div ref={mapContainer} className="map-container" />
      <div className="task-drawer">
        <h3>Tasking</h3>
        <p>Click on map to send "Goto" task to first unit</p>
      </div>
    </div>
  )
}

export default App