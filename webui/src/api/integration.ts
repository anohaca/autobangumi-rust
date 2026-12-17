import type { BangumiAPI } from '#/bangumi';
import { apiRequest } from '@/utils/axios';

export interface AniRssMetadata {
  bgmId?: number;
  bgmName?: string;
  title?: string;
  jpTitle?: string;
  season?: string;
  score?: number;
  image?: string;
  releaseDate?: string;
  weekLabel?: string;
  notFound?: boolean;
  error?: string;
  cachedAt?: number;
  aniRssCheckedAt?: number;
  aniRssError?: string;
  aniRssMatchedBy?: '中文' | '日文';
  aniRssMatchVersion?: number;
}

export interface AniRssItem {
  rule: BangumiAPI;
  metadata: AniRssMetadata;
}

export interface AniRssCache {
  items: AniRssItem[];
  cached: number;
  refreshed: number;
  updatedAt?: number;
}

export const apiIntegration = {
  async getAniRssCache() {
    return apiRequest.get<AniRssCache>('api/v1/integration/ani-rss');
  },
};
