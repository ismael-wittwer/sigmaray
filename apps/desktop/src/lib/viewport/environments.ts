import * as THREE from "three";
import { RoomEnvironment } from "three/examples/jsm/environments/RoomEnvironment.js";

export type EnvName = "studio" | "overcast" | "dusk";

/** A sky dome with a vertical gradient and optional bright patches, for PMREM prefiltering. */
function gradientScene(top: string, horizon: string, bottom: string, lights: { dir: [number, number, number]; color: string; size: number; power: number }[]): THREE.Scene {
  const scene = new THREE.Scene();
  const sky = new THREE.Mesh(
    new THREE.SphereGeometry(50, 64, 32),
    new THREE.ShaderMaterial({
      side: THREE.BackSide,
      depthWrite: false,
      uniforms: { top: { value: new THREE.Color(top) }, horizon: { value: new THREE.Color(horizon) }, bottom: { value: new THREE.Color(bottom) } },
      vertexShader: "varying vec3 vDir; void main() { vDir = normalize(position); gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }",
      fragmentShader:
        "uniform vec3 top; uniform vec3 horizon; uniform vec3 bottom; varying vec3 vDir;" +
        "void main() { float y = vDir.y; vec3 c = y > 0.0 ? mix(horizon, top, pow(y, 0.6)) : mix(horizon, bottom, pow(-y, 0.4)); gl_FragColor = vec4(c, 1.0); }",
    }),
  );
  scene.add(sky);
  for (const l of lights) {
    const m = new THREE.Mesh(new THREE.SphereGeometry(l.size, 16, 8), new THREE.MeshBasicMaterial({ color: new THREE.Color(l.color).multiplyScalar(l.power) }));
    m.position.set(...l.dir).normalize().multiplyScalar(40);
    scene.add(m);
  }
  return scene;
}

export function buildEnvironment(pmrem: THREE.PMREMGenerator, name: EnvName): THREE.Texture {
  if (name === "studio") return pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
  if (name === "overcast") {
    return pmrem.fromScene(gradientScene("#c9d3de", "#e8ebee", "#55595f", [{ dir: [0.2, 1, 0.3], color: "#ffffff", size: 14, power: 1.6 }]), 0.03).texture;
  }
  return pmrem.fromScene(
    gradientScene("#1d2742", "#f0a56c", "#141518", [
      { dir: [-1, 0.18, -0.4], color: "#ffd2a1", size: 3.2, power: 14 },
      { dir: [1, 0.6, 0.8], color: "#6f86c9", size: 10, power: 0.9 },
    ]),
    0.02,
  ).texture;
}
