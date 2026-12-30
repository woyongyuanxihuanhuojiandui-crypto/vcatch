import html
import json
import re

from yt_dlp.extractor.common import InfoExtractor
from yt_dlp.utils import ExtractorError


class MrdsIE(InfoExtractor):
    _VALID_URL = r'https?://(?:www\.)?mrds\d+\.com/archives/(?P<id>\d+)'

    def _real_extract(self, url):
        video_id = self._match_id(url)
        webpage = self._download_webpage(url, video_id)
        title = (
            self._html_search_meta(['og:title', 'twitter:title'], webpage, default=None)
            or self._html_extract_title(webpage)
            or video_id
        )
        title = re.sub(r'\s*-\s*每日大赛\s*$', '', title).strip()

        configs = []
        for _, raw in re.findall(r'class=["\'][^"\']*\bdplayer\b[^"\']*["\'][^>]*data-config=([\'"])(.*?)\1', webpage, re.S):
            try:
                configs.append(json.loads(html.unescape(raw)))
            except ValueError:
                continue
        if not configs:
            for _, raw in re.findall(r'data-config=([\'"])(.*?)\1', webpage, re.S):
                try:
                    cfg = json.loads(html.unescape(raw))
                except ValueError:
                    continue
                if isinstance(cfg, dict) and (cfg.get('video') or cfg.get('video_h265')):
                    configs.append(cfg)

        entries = []
        headers = {'Referer': url}
        for idx, cfg in enumerate(configs, 1):
            entry_id = video_id if len(configs) == 1 else f'{video_id}-{idx}'
            formats = []
            h264_url = (cfg.get('video') or {}).get('url')
            h265_url = (cfg.get('video_h265') or {}).get('url')
            if h264_url:
                for fmt in self._extract_m3u8_formats(
                    h264_url, entry_id, 'mp4', m3u8_id='hls-h264', entry_protocol='m3u8_native', fatal=False,
                ):
                    fmt['preference'] = 1
                    formats.append(fmt)
            if h265_url:
                for fmt in self._extract_m3u8_formats(
                    h265_url, entry_id, 'mp4', m3u8_id='hls-h265', entry_protocol='m3u8_native', fatal=False,
                ):
                    fmt['preference'] = -1
                    formats.append(fmt)
            if formats:
                entries.append({
                    'id': entry_id,
                    'title': title if len(configs) == 1 else f'{title} ({idx})',
                    'formats': formats,
                    'http_headers': headers,
                })

        if not entries:
            raise ExtractorError('No playable DPlayer video found', expected=True)
        if len(entries) == 1:
            return entries[0]
        return self.playlist_result(entries, video_id, title)
