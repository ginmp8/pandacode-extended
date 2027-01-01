import { search } from '../features/search/index.ts';

export function start(): string[] {
  return search('panda');
}
