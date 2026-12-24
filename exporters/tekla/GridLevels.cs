// The levels of a Tekla grid, from its Z coordinates and labels.
// No Tekla types here, so TriangulatorTest can test it without Tekla.

using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;

namespace IfcNext.Tekla
{
    public static class GridLevels
    {
        /// <summary>
        /// The levels, lowest first. Unlike X and Y, which are distances from line to line,
        /// each Z coordinate is a height above the grid's origin: "0.00 6000.00 8000.00".
        /// In "0 3*3000" each repeat goes on from the level before it: 0, 3000, 6000, 9000.
        /// </summary>
        public static List<(string name, double z)> Parse(string coordinates, string labels, double originZ)
        {
            var names = Words(labels);
            var levels = new List<(string name, double z)>();
            void Add(double z) => levels.Add((levels.Count < names.Length ? names[levels.Count] : "Level " + levels.Count, z));
            double last = 0;
            foreach (var word in Words(coordinates))
            {
                var bits = word.Split('*');
                double value = double.Parse(bits[bits.Length - 1], CultureInfo.InvariantCulture);
                if (bits.Length == 1) Add(originZ + (last = value));
                else for (int n = int.Parse(bits[0], CultureInfo.InvariantCulture); n > 0; n--) Add(originZ + (last += value));
            }
            return levels.OrderBy(l => l.z).ToList();
        }

        static string[] Words(string s) => (s ?? "").Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries);
    }
}
