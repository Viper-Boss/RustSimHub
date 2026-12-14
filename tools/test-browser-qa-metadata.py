#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Verify local QA metadata with in-memory responses and no sockets or certificates."""
from email.message import Message
import importlib.util
from io import BytesIO
from pathlib import Path
import ssl
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

TOOLS = Path(__file__).resolve().parent


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, TOOLS / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


configurator = load('configurator', 'run-product-configurator.py')
proxy = load('qa_proxy', 'browser-owner-qa-proxy.py')
kernel = load('kernel_fixture', 'nkn-build/sdk-managed/root_kernel_fixture.py')


class QaMetadataTests(unittest.TestCase):
    def test_static_types(self):
        for name, mime in [('index.html', 'text/html'), ('src/app.js', 'text/javascript'),
                           ('assets/icon.svg', 'image/svg+xml'), ('module.wasm', 'application/wasm'),
                           ('manifest.webmanifest', 'application/manifest+json'),
                           ('other.unknown', 'application/octet-stream')]:
            self.assertEqual(configurator.asset_type(Path(name)), mime)

    def test_known_edge_metadata(self):
        edge = (TOOLS.parent / 'crates/edge/src/linux.rs').read_text(encoding='utf8')
        for name, values in proxy._EDGE_HEADERS.items():
            for value in values:
                self.assertEqual(proxy.edge_headers([(name.lower(),value)]), {name:value})
                if name != 'Content-Type':
                    self.assertIn('"'+value+'"', edge)

    def response(self, headers):
        handler = object.__new__(proxy.Handler)
        handler.path, handler.command = '/', 'GET'
        handler.headers = Message()
        handler.headers['Host'] = '127.0.0.1:18448'
        handler.rfile, handler.wfile = BytesIO(), BytesIO()
        handler.request_version = 'HTTP/1.1'
        handler.requestline = 'GET / HTTP/1.1'
        handler.connection = Mock()
        args = SimpleNamespace(port=18448, source_client=False)
        with patch.multiple(proxy, create=True, a=args, address='fixture.invalid',
                            context=object(), upstream='https://fixture.invalid:8448'), \
                patch.object(proxy.http.client, 'HTTPSConnection') as connection:
            reply = connection.return_value.getresponse.return_value
            reply.status = 200
            reply.getheaders.return_value = headers
            reply.read.return_value = b'fixture'
            handler.forward()
            connection.return_value.close.assert_called_once()
        return handler.wfile.getvalue().split(b'\r\n\r\n',1)

    def test_proxy_owns_framing(self):
        head, body = self.response([('content-type','text/html; charset=utf-8'),
                                    ('cache-control','no-store'), ('content-length','70'),
                                    ('x-other','local-test')])
        self.assertEqual(body,b'fixture')
        self.assertIn(b'Content-Type: text/html; charset=utf-8',head)
        self.assertIn(b'Cache-Control: no-store',head)
        self.assertEqual(head.lower().count(b'content-length:'),1)
        self.assertIn(b'Content-Length: 7',head.split(b'\r\n'))
        self.assertNotIn(b'local-test',head)

    def test_invalid_metadata_rejected_before_response(self):
        for headers in [[('Content-Type','unrecognized')],
                        [('Cache-Control','no-store'),('cache-control','no-store')],
                        [('X-Frame-Options','DENY\n')]]:
            head, body = self.response(headers)
            self.assertTrue(head.startswith(b'HTTP/1.1 502 '))
            self.assertEqual(head.count(b'HTTP/1.1'),1)
            self.assertEqual(body,b'')

    def test_fixture_tls_floor(self):
        context = kernel.node_tls_context()
        self.assertEqual(context.protocol,ssl.PROTOCOL_TLS_SERVER)
        self.assertGreaterEqual(context.minimum_version,ssl.TLSVersion.TLSv1_2)


if __name__ == '__main__':
    unittest.main()
