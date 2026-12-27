import importlib.util
import struct
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "gdb_checkpoint_grid", Path(__file__).with_name("gdb_checkpoint_grid.py"))
grid = importlib.util.module_from_spec(spec)
spec.loader.exec_module(grid)

# COURSE01 header 0xc0..0xd8 as stored in retail.
COURSE01 = struct.pack(">4f2I", -964.607666015625, -352.02020263671875,
                       248.58457946777344, 302.4815368652344, 8, 8)


class FakeImage:
    def __init__(self, base, data):
        self.base, self.data = base, data

    def read(self, address, size):
        offset = address - self.base
        return self.data[offset:offset + size]


class GridCellTests(unittest.TestCase):
    def test_start_line_is_cell_11(self):
        self.assertEqual(grid.grid_cell(COURSE01, 0.0, 0.0), 11)

    def test_first_straight_is_cell_3(self):
        self.assertEqual(grid.grid_cell(COURSE01, 1.0, -117.0), 3)

    def test_coordinates_floor_and_clamp(self):
        self.assertEqual(grid.grid_cell(COURSE01, -10000.0, -10000.0), 0)
        self.assertEqual(grid.grid_cell(COURSE01, 10000.0, 10000.0), 63)
        # Just below a cell edge floors to the lower cell.
        edge = -964.607666015625 + 248.58457946777344
        self.assertEqual(grid.grid_cell(COURSE01, edge - 0.01, -352.0), 0)

    def test_signed32(self):
        self.assertEqual(grid.signed32(0xFFFFFFFF), -1)
        self.assertEqual(grid.signed32(6), 6)

    def test_read_list_stops_at_negative_terminator(self):
        image = FakeImage(0x1000, struct.pack(">5h", 0, 4, 8, -1, 9))
        self.assertEqual(grid.read_list(image, 0x1000), [0, 4, 8])

    def test_read_list_rejects_missing_terminator(self):
        image = FakeImage(0x1000, struct.pack(">3h", 1, 2, 3) + b"\0" * 8)
        with self.assertRaises(Exception):
            grid.read_list(image, 0x1000, limit=3)


if __name__ == "__main__":
    unittest.main()
