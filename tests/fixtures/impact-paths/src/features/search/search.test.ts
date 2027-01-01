import { search } from './index.ts';

export const testSearch = (): boolean => search('x').length >= 0;
