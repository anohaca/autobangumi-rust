export interface RSS {
  id: number;
  name: string;
  url: string;
  aggregate: boolean;
  aggregate_deduplicate: boolean;
  parser: string;
  enabled: boolean;
}

export function createRssTemplate(): RSS {
  return {
    id: 0,
    name: '',
    url: '',
    aggregate: false,
    aggregate_deduplicate: false,
    parser: 'mikan',
    enabled: true,
  };
}
