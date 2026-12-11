// Where live sockets come from: the browser WebSocket by default, the fake server in mock mode.
import { browserSocket, type SocketLike } from './connection';

let factory: () => SocketLike = browserSocket;

export function setSocketFactory(f: () => SocketLike): void {
  factory = f;
}

export function createLiveSocket(): SocketLike {
  return factory();
}
