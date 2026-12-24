"""Exercise the image probe without a running server."""
import unittest
from unittest.mock import MagicMock, patch
from urllib.error import HTTPError, URLError

from image_http import wait_ready

BASE = "http://localhost"


def http_error(code):
    return HTTPError(BASE + "/readyz", code, "test", {}, None)


@patch("image_http.time.sleep")
@patch("image_http.urlopen")
class ReadinessTests(unittest.TestCase):
    def test_connection_then_warmup_then_ready(self, request, sleep):
        ready = MagicMock(status=200, headers={"Cache-Control": "private, no-store"})
        ready.__enter__.return_value = ready
        ready.read.return_value = b"ready\n"
        request.side_effect = [URLError("starting"), http_error(503), ready]
        wait_ready(BASE, 120)
        self.assertEqual(sleep.call_count, 2)
        self.assertEqual(request.call_count, 3)

    def test_unexpected_http_error_fails_immediately(self, request, sleep):
        request.side_effect = http_error(404)
        with self.assertRaises(HTTPError):
            wait_ready(BASE, 120)
        sleep.assert_not_called()

    def test_not_ready_is_not_success(self, request, sleep):
        response = request.return_value.__enter__.return_value
        response.status = 200
        response.read.return_value = b"not ready\n"
        with self.assertRaisesRegex(AssertionError, "Unexpected /readyz"):
            wait_ready(BASE, 120)
        sleep.assert_not_called()

    def test_warmup_deadline(self, request, sleep):
        request.side_effect = http_error(503)
        with patch("image_http.time.monotonic", side_effect=[0, 0, 0.1, 0.25]):
            with self.assertRaisesRegex(RuntimeError, "timed out.*503"):
                wait_ready(BASE, 0.25)
        request.assert_called_once_with(BASE + "/readyz", timeout=0.25)
        sleep.assert_called_once_with(0.15)


if __name__ == "__main__":
    unittest.main()
