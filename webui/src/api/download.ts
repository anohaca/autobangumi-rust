import type { BangumiAPI, BangumiRule } from '#/bangumi';
import type { RSS } from '#/rss';
import type { ApiSuccess } from '#/api';
import { toBangumiApi, toBangumiRule } from '@/api/bangumi';
import { apiRequest } from '@/utils/axios';

export const apiDownload = {
  /**
   * 解析 RSS 链接
   * @param rss_item - RSS 链接
   */
  async analysis(rss_item: RSS) {
    const data = await apiRequest.post<BangumiAPI>(
      'api/v1/rss/analysis',
      rss_item
    );
    return toBangumiRule(data);
  },

  /**
   * 旧番
   * @param bangumiData - Bangumi 数据
   */
  async collection(bangumiData: BangumiRule) {
    const postData = toBangumiApi(bangumiData);
    return apiRequest.post<ApiSuccess>('api/v1/rss/collect', postData);
  },

  /**
   * 新番
   * @param bangumiData - Bangumi 数据
   */
  async subscribe(bangumiData: BangumiRule, rss: RSS) {
    const bangumi = toBangumiApi(bangumiData);
    const postData = {
      data: bangumi,
      rss,
    };
    return apiRequest.post<ApiSuccess>('api/v1/rss/subscribe', postData);
  },
};
