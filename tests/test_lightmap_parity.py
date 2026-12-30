import contextlib
import io
import sys
import unittest
from pathlib import Path
from unittest import mock

from tools import test_lightmap_parity as lightmap


class NamedProofTests(unittest.TestCase):
    def test_the_bit_exact_test_reads_the_given_resources_and_compares_every_texel(self):
        envs = []
        argv = ['test_lightmap_parity.py', '--resources', 'prepared']
        with mock.patch.object(lightmap, 'record', return_value=Path('witness/witness.json')), \
                mock.patch.object(lightmap.harness, 'lib_test_binary', return_value='render-tests'), \
                mock.patch.object(lightmap.harness, 'run_tests', lambda *_, env, **__: envs.append(env)), \
                mock.patch.object(sys, 'argv', argv), mock.patch.dict('os.environ', clear=False) as environ:
            environ.pop('SUNRISE_GPU_TESTS_REQUIRE_ADAPTER', None)
            with contextlib.redirect_stdout(io.StringIO()):
                lightmap.main()
        [env] = envs
        self.assertEqual(env['SUNRISE_TEST_RESOURCES'], str(Path('prepared').resolve()))
        self.assertEqual(env['SUNRISE_GPU_TESTS_REQUIRE_ADAPTER'], '1')
        self.assertEqual(env['SUNRISE_LIGHTMAP_WITNESS'], str(Path('witness/witness.json')))


if __name__ == '__main__':
    unittest.main()
