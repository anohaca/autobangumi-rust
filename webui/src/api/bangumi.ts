import { omit } from 'radash';
import type { BangumiAPI, BangumiRule } from '#/bangumi';
import type { ApiSuccess } from '#/api';
import { apiRequest } from '@/utils/axios';

export function toBangumiRule(bangumi: BangumiAPI): BangumiRule {
  return {
    ...bangumi,
    filter: bangumi.filter.split(','),
    rss_link: bangumi.rss_link.split(','),
  };
}

export function toBangumiApi(bangumi: BangumiRule): BangumiAPI {
  return {
    ...bangumi,
    filter: bangumi.filter.join(','),
    rss_link: bangumi.rss_link.join(','),
  };
}

export const apiBangumi = {
  /**
   * 获取所有 bangumi 数据
   * @returns 所有 bangumi 数据
   */
  async getAll() {
    const data = await apiRequest.get<BangumiAPI[]>('api/v1/bangumi/get/all');
    return data.map(toBangumiRule);
  },

  /**
   * 获取指定 bangumiId 的规则
   * @param bangumiId  bangumi id
   * @returns 指定 bangumi 的规则
   */
  async getRule(bangumiId: number) {
    const data = await apiRequest.get<BangumiAPI>(
      `api/v1/bangumi/get/${bangumiId}`
    );
    return toBangumiRule(data);
  },

  /**
   * 更新指定 bangumiId 的规则
   * @param bangumiId - 需要更新的 bangumi 的 id
   * @param bangumiRule
   * @returns axios 请求返回的数据
   */
  async updateRule(bangumiId: number, bangumiRule: BangumiRule) {
    const rule = toBangumiApi(bangumiRule);
    const post = omit(rule, ['id']);
    return apiRequest.patch<ApiSuccess>(
      `api/v1/bangumi/update/${bangumiId}`,
      post
    );
  },

  /**
   * 删除指定 bangumiId 的数据库规则，会在重新匹配到后重建
   * @param bangumiId - 需要删除的 bangumi 的 id
   * @param file - 是否同时删除关联文件。
   * @returns axios 请求返回的数据
   */
  async deleteRule(bangumiId: number | number[], file: boolean) {
    let url = 'api/v1/bangumi/delete';
    let ids: undefined | number[];

    if (typeof bangumiId === 'number') {
      url = `${url}/${bangumiId}`;
    } else {
      url = `${url}/many`;
      ids = bangumiId;
    }

    return apiRequest.delete<ApiSuccess>(url, {
      data: ids,
      params: {
        file,
      },
    });
  },

  /**
   * 删除指定 bangumiId 的规则。如果 file 为 true，则同时删除关联文件。
   * @param bangumiId - 需要删除规则的 bangumi 的 id。
   * @param file - 是否同时删除关联文件。
   * @returns axios 请求返回的数据
   */
  async disableRule(bangumiId: number | number[], file: boolean) {
    let url = 'api/v1/bangumi/disable';
    let ids: undefined | number[];

    if (typeof bangumiId === 'number') {
      url = `${url}/${bangumiId}`;
    } else {
      url = `${url}/many`;
      ids = bangumiId;
    }

    return apiRequest.patch<ApiSuccess>(url, ids, {
      params: { file },
    });
  },

  /**
   * 启用指定 bangumiId 的规则
   * @param bangumiId - 需要启用的 bangumi 的 id
   */
  async enableRule(bangumiId: number) {
    return apiRequest.patch<ApiSuccess>(`api/v1/bangumi/enable/${bangumiId}`);
  },

  /**
   * 重置所有 bangumi 数据
   */
  async resetAll() {
    return apiRequest.post<ApiSuccess>('api/v1/bangumi/reset/all');
  },

  /**
   * 刷新所有没有海报的 bangumi 海报
   */
  async refreshPoster() {
    return apiRequest.post<ApiSuccess>('api/v1/bangumi/refresh/poster/all');
  },
};
