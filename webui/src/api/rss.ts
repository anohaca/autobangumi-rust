import type { RSS } from '#/rss';
import type { Torrent } from '#/torrent';
import type { ApiSuccess } from '#/api';
import { apiRequest } from '@/utils/axios';

export const apiRSS = {
  async get() {
    return apiRequest.get<RSS[]>('api/v1/rss');
  },

  async add(rss: RSS) {
    return apiRequest.post<ApiSuccess>('api/v1/rss/add', rss);
  },

  async delete(rss_id: number) {
    return apiRequest.delete<ApiSuccess>(`api/v1/rss/delete/${rss_id}`);
  },

  async deleteMany(rss_list: number[]) {
    return apiRequest.delete<ApiSuccess>(`api/v1/rss/delete/many`, {
      data: rss_list,
    });
  },

  async disable(rss_id: number) {
    return apiRequest.patch<ApiSuccess>(`api/v1/rss/disable/${rss_id}`);
  },

  async disableMany(rss_list: number[]) {
    return apiRequest.patch<ApiSuccess>(`api/v1/rss/disable/many`, rss_list);
  },

  async update(rss_id: number, rss: RSS) {
    return apiRequest.patch<ApiSuccess>(`api/v1/rss/update/${rss_id}`, rss);
  },

  async enableMany(rss_list: number[]) {
    return apiRequest.patch<ApiSuccess>(`api/v1/rss/enable/many`, rss_list);
  },

  async refreshAll() {
    return apiRequest.post<ApiSuccess>('api/v1/rss/refresh/all');
  },

  async refresh(rss_id: number) {
    return apiRequest.post<ApiSuccess>(`api/v1/rss/refresh/${rss_id}`);
  },

  async getTorrent(rss_id: number) {
    return apiRequest.get<Torrent[]>(`api/v1/rss/torrent/${rss_id}`);
  },
};
