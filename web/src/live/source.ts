// Where live sockets come from: the browser WebSocket to /api/ws.
import { browserSocket, type SocketLike } from './connection';

export function createLiveSocket(): SocketLike {
  return browserSocket();
}
