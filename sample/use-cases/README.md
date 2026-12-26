# 122 use cases

Questions that people really asked about IFC files, in forums (Autodesk, Graphisoft, buildingSMART, OSArch, Trimble,
Safe Software, Rhino, SketchUp, Solibri, Stack Overflow) and in GitHub issues, each answered with a short Python script.
Every script checks its own answer, so the folder is also a test of ifcnext on real tasks.

```
pip install ifcnext
python cases/013_elements_per_storey.py              # one case, on its example model
python cases/013_elements_per_storey.py mine.ifc     # the same on your own file, without the check
python run_all.py                                    # all cases
```

You need Python 3.9 or newer and ifcnext 0.9.0 or newer, nothing else. Cases that use `materials()` or `set_material` (106, 110, 114 to 122) need the version after 0.9.0. Files are written to `out/`. To use a build of this repository instead
of the package, set `IFCNEXT_LIB` to the library (`target/debug/libifcnext.so`, `ifcnext.dll` or `libifcnext.dylib`).

The text of every case is the same: what is needed, who asked, and the code. The need is in our own words. Read the linked page for the
original question.

## Cases

<!-- cases -->

### Open and read a file

| Case | What it does | Asked in |
|---|---|---|
| [001](cases/001_schema_version.py) | Tell which IFC version a file is | [IFC Schema Identifier](https://forums.buildingsmart.org/t/ifc-schema-identifier/4802) |
| [002](cases/002_open_ifc43.py) | Open an IFC 4.3 file that other programs refuse | [IFC 4.3 add-on: files are not openable](https://forums.autodesk.com/t5/civil-3d-forum/ifc-4-3-update-2-add-on-with-civil-3d-2023-files-arent-openable/td-p/12834952) |
| [003](cases/003_file_summary.py) | Get a summary of a file you have never seen | [Feature request: add command for a file summary](https://github.com/IfcOpenShell/IfcOpenShell/issues/2183) |
| [004](cases/004_who_made_it.py) | Find which program and version wrote the file | [IFC file conversion fails, previously worked](https://community.trimble.com/question/ifc-file-conversion-fails-previously-worked-with-same-file-app-update-this-morning) |
| [005](cases/005_compressed_model.py) | Read a compressed model without unpacking it | [Reduce IFC file](https://community.graphisoft.com/t5/Collaboration-with-other/Reduce-IFC-file/td-p/605683) |
| [006](cases/006_open_from_memory.py) | Open a model that never touches the disk | [Exporting models data to DB in a reliable and useful manner](https://forums.buildingsmart.org/t/exporting-models-data-to-db-in-a-reliable-and-useful-manner/6034) |
| [007](cases/007_cut_off_upload.py) | Notice that a file was cut off | [cli: truncated and header-only IFC files parse successfully](https://github.com/LTplus-AG/ifc-lite/issues/5532) |
| [008](cases/008_not_an_ifc_file.py) | Refuse what is not an IFC file | [A Git LFS pointer stub parses as an empty model instead of failing](https://github.com/bldrs-ai/conway/issues/486) |
| [009](cases/009_accents.py) | Read names with accents | [IFC character encoding control](https://community.graphisoft.com/t5/Collaboration-with-other/IFC-character-encoding-control/td-p/381223) |
| [010](cases/010_apostrophes.py) | Read and filter values with an apostrophe | [How do we properly handle apostrophes in IfcLabel?](https://forums.buildingsmart.org/t/how-do-we-properly-handle-apostrophes-in-ifclabel/4231) |
| [011](cases/011_big_numbers.py) | Keep large numbers exact | [IfcInteger values outside the signed 32-bit range are truncated](https://github.com/ThatOpen/engine_web-ifc/issues/2148) |
| [012](cases/012_raw_entity.py) | Follow the references of one entity | [Which element does the IFC opening id need to be written to?](https://community.safe.com/transformers-9/which-element-does-the-ifc-opening-id-need-to-be-written-to-23095) |

### Building structure

| Case | What it does | Asked in |
|---|---|---|
| [013](cases/013_elements_per_storey.py) | Count the elements of each storey | [Link IfcWalls with IfcBuildingStorey](https://community.osarch.org/discussion/comment/26795/) |
| [014](cases/014_storey_heights.py) | List storeys with elevation and height | [How to know IfcSpace level floor](https://community.safe.com/transformers-9/how-to-know-ifcspace-level-floor-8474) |
| [015](cases/015_model_tree.py) | Print the structure of a project | [IFC hierarchy retrieval: get elements under IfcSpace](https://github.com/xBimTeam/XbimEssentials/issues/76) |
| [016](cases/016_elements_in_a_room.py) | List what stands in a room | [IfcSpaces unexpectedly embed other objects](https://community.graphisoft.com/t5/Collaboration-with-other/IfcSpaces-unexpectedly-embed-other-objects/td-p/366746) |
| [017](cases/017_loose_elements.py) | Find elements that belong to no storey | [MEP IFC does not show location data](https://community.trimble.com/question/mep-ifc-does-not-show-location-data) |
| [018](cases/018_fire_zones.py) | List the fire compartments of a storey | [IfcSpatialZone and IfcExternalSpatialElement confusion](https://forums.buildingsmart.org/t/ifcspatialzone-and-ifcexternalspatialelement-confusion-about-low-to-high-levels-in-spatial-tree/3495) |
| [019](cases/019_wall_of_a_door.py) | Find the wall that holds each door | [Relationships in IFC](https://community.osarch.org/discussion/comment/8824) |
| [020](cases/020_rooms_of_a_door.py) | Find the rooms on both sides of a door | [Reference spaces syntax in door schedules](https://community.osarch.org/discussion/comment/24415) |
| [021](cases/021_parts_of_an_assembly.py) | List the parts of a steel assembly | [IFC exported from Tekla creates duplicate elements when linked in Revit](https://forums.autodesk.com/t5/revit-architecture-forum/ifc-exported-from-tekla-when-bind-link-in-revit-creates/m-p/12680967) |
| [022](cases/022_elements_of_a_system.py) | List the elements of a system | [Group IfcPipeSegment elements as IfcSystem](https://forums.sketchup.com/t/group-ifcpipesegment-elements-as-ifcsystem/229471) |
| [023](cases/023_follow_the_pipe.py) | Follow a pipe run from port to port | [I need a IfcDistributionSystem and Circuit doctor](https://community.osarch.org/discussion/comment/24061) |
| [024](cases/024_proxy_share.py) | Measure how much of a model has no real class | [SketchUp 2023.1 IFC importer broken](https://forums.sketchup.com/t/sketchup-2023-1-ifc-importer-broken/242494) |

### Properties and quantities

| Case | What it does | Asked in |
|---|---|---|
| [025](cases/025_wall_quantities.py) | Read the quantities of the walls | [Empty list of quantity sets in IFC file](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/2914) |
| [026](cases/026_wall_area_from_shape.py) | Get the area of a wall that has no quantities | [To get the area of a wall](https://community.osarch.org/discussion/1336/) |
| [027](cases/027_wall_height.py) | Find the height of each wall | [How to find wall height](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/3028) |
| [028](cases/028_type_properties.py) | Read properties that are kept on the type | [Properties and values not shown in Solibri](https://society.solibri.com/topic/3128/properties-and-values-not-shown-in-solibri) |
| [029](cases/029_which_properties_exist.py) | See which properties the model really has | [Missing properties with custom property set mapping file](https://community.osarch.org/discussion/2668/missing-properties-when-exporting-ifc-from-revit-using-custom-property-set-mapping-txt-file) |
| [030](cases/030_property_with_spaces.py) | Filter on a property whose name has spaces | [Select similar: property name contains space](https://github.com/IfcOpenShell/IfcOpenShell/issues/7774) |
| [031](cases/031_room_schedule.py) | Make a room schedule with areas | [Revit: schedule as property sets missing area and perimeter in IFC](https://forums.autodesk.com/t5/revit-architecture-forum/revit-schedule-as-property-sets-missing-area-and-perimeter-in/td-p/8835632) |
| [032](cases/032_room_area_from_shape.py) | Get room areas when the file has none | [SVG floorplan: space names and areas](https://community.osarch.org/discussion/166/) |
| [033](cases/033_concrete_volume.py) | Add up the concrete of the whole building | [Concrete volume](https://forums.autodesk.com/t5/revit-architecture-forum/concrete-volume/m-p/8594268) |
| [034](cases/034_volume_per_material.py) | Get volumes per material from the shapes | [How to extract IFC quantity volume?](https://discourse.mcneel.com/t/how-to-extract-ifc-quantity-volume/127645) |
| [035](cases/035_wall_layers.py) | List the layers of a wall | [Get wall layers and materials](https://community.osarch.org/discussion/510/) |
| [036](cases/036_layer_volumes.py) | Split a wall volume over its layers | [Wall material layers volume](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/3188) |
| [037](cases/037_wall_thickness.py) | Find the thickness of a wall from its shape | [Determine wall thickness from geometry](https://community.osarch.org/discussion/140) |
| [038](cases/038_classification_codes.py) | List elements by classification code | [How to export IfcClassificationReference data to CSV](https://community.osarch.org/discussion/1848/) |
| [039](cases/039_unit_of_a_value.py) | Know the unit of a value | [Unit measure does not show up with some quantity type](https://github.com/IfcOpenShell/IfcOpenShell/issues/2207) |
| [040](cases/040_feet_two_kinds.py) | Tell US survey feet from international feet | [IFC imports in wrong location (US foot)](https://community.trimble.com/discussion/ifc-imports-in-wrong-location) |
| [041](cases/041_steel_weight.py) | Add up the weight of a steel structure | [Advance Steel weight export to IFC](https://forums.autodesk.com/t5/advance-steel-ideas/advance-steel-weight-export-to-ifc/idi-p/10120011) |
| [042](cases/042_rebar_weight.py) | Weigh rebar groups, not single bars | [Weight of rebar group](https://community.trimble.com/question/weight-of-rebar-group-tc) |

### Tables for other programs

| Case | What it does | Asked in |
|---|---|---|
| [043](cases/043_csv_for_excel.py) | Export a door list that opens right in Excel | [Are there any instructions on using IfcCSV as a standalone script?](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/3266) |
| [044](cases/044_excel_workbook.py) | Export the whole model to an Excel workbook | [IFC based quantity takeoff](https://community.graphisoft.com/t5/Project-data-BIM/IFC-based-Quantity-takeoff/td-p/376683) |
| [045](cases/045_sqlite.py) | Ask questions in SQL | [Storing IFC models with SQLite](https://forums.buildingsmart.org/t/storing-ifc-models-with-sqlite/2404) |
| [046](cases/046_parquet.py) | Export flat data for pandas, DuckDB or Power BI | [IFC flat data](https://forums.buildingsmart.org/t/ifc-flat-data/4044) |
| [047](cases/047_load_into_postgres.py) | Load elements into PostgreSQL | [Transfer data from IFC file to PostgreSQL database](https://community.safe.com/data-7/transfer-data-from-ifc-file-to-postgresql-database-9806) |
| [048](cases/048_schedule_to_p6.py) | Move a construction schedule to Primavera P6 | [4D BIM scheduling export as IFC?](https://forums.buildingsmart.org/t/4d-bim-scheduling-export-as-ifc/4686) |
| [049](cases/049_cost_estimate.py) | Price a model with a price list | [Extracting data from IFC to estimation software](https://forums.buildingsmart.org/t/help-regarding-extracting-importing-data-from-ifc-to-estimation-software/3953) |
| [050](cases/050_embodied_carbon.py) | Estimate the embodied carbon of a structure | [Whole Building Lifecycle Analysis](https://community.osarch.org/discussion/comment/22015) |

### Check the quality of a model

| Case | What it does | Asked in |
|---|---|---|
| [051](cases/051_ids_check.py) | Check a model against an IDS file | [Facet optionality is not completely supported](https://github.com/IfcOpenShell/IfcOpenShell/issues/6323) |
| [052](cases/052_ids_boolean.py) | Check a yes or no property with IDS | [BlenderBIM IDS boolean value verification](https://community.osarch.org/discussion/comment/17685) |
| [053](cases/053_checks_in_a_table.py) | Let the BIM manager write checks in a table | [In general: where are requirements mapped in the IFC?](https://forums.buildingsmart.org/t/in-general-where-are-requirements-mapped-in-the-ifc/2413) |
| [054](cases/054_schema_check.py) | Check a file against the IFC standard | [Can a file be validated if the validation service is a moving target?](https://forums.buildingsmart.org/t/can-a-file-be-validated-if-the-validation-service-is-a-moving-target/6650) |
| [055](cases/055_misspelt_names.py) | Find misspelt standard properties | [GrossFootprintArea spelling in IFC4X3](https://github.com/Autodesk/revit-ifc/issues/1024) |
| [056](cases/056_shape_without_content.py) | Find elements whose shape is empty | [Missing MappedRepresentation](https://github.com/Autodesk/revit-ifc/issues/1006) |
| [057](cases/057_type_of_another_class.py) | Find elements whose type has another class | [IfcFurnishingElement typed by IfcFurnitureType](https://github.com/Autodesk/revit-ifc/issues/1007) |
| [058](cases/058_quantities_against_shape.py) | Compare the stated volume with the shape | [Qto_SlabBaseQuantities scaled twice](https://github.com/Autodesk/revit-ifc/issues/1026) |
| [059](cases/059_same_guid_twice.py) | Find a GlobalId that is used twice | [IfcDiff silently ignores duplicate GlobalIds](https://github.com/IfcOpenShell/IfcOpenShell/issues/10595) |
| [060](cases/060_fire_rating_of_wall_and_door.py) | Check the fire rating of a door against its wall | [Door fire rating](https://community.graphisoft.com/t5/Collaboration-with-other/Door-fire-rating/td-p/221840) |
| [061](cases/061_naming_rule.py) | Check names against a naming convention | [Naming LightingFixtures](https://community.osarch.org/discussion/comment/17431) |
| [062](cases/062_undeclared_unit.py) | Notice a value whose unit is not declared | [Default for a derived unit that is not set in the file](https://forums.buildingsmart.org/t/what-is-the-default-for-a-derived-unit-that-isnt-set-in-the-file/5759) |
| [063](cases/063_position_in_ifc2x3.py) | Read a map position from an IFC2X3 file | [IFCgref to correct geo-referencing](https://community.osarch.org/discussion/2224/ifcgref-to-correct-geo-referencing) |
| [064](cases/064_has_a_map_position.py) | Tell whether a model knows its place on the map | [Use of SURVEY POINT in AC29](https://community.graphisoft.com/t5/Collaboration-with-other/use-of-SURVEY-POINT-in-AC29/td-p/683840) |

### 3D shapes

| Case | What it does | Asked in |
|---|---|---|
| [065](cases/065_glb_for_the_web.py) | Turn a model into glTF for a web viewer | [Converting IFC format to glTF](https://community.khronos.org/t/converting-ifc-format-to-gltf/107091) |
| [066](cases/066_click_to_properties.py) | Show properties when the user clicks a mesh | [IFC loader with three.js](https://discourse.threejs.org/t/ifc-loader-with-threejs/67600) |
| [067](cases/067_obj_for_rendering.py) | Export a storey to OBJ | [Convert IFC to OBJ](https://community.safe.com/data-7/convert-ifc-to-obj-15152) |
| [068](cases/068_stl_for_printing.py) | Make an STL file for a 3D printer | [3D printing](https://community.graphisoft.com/t5/Documentation/3D-printing/m-p/119085/highlight/true) |
| [069](cases/069_corner_points.py) | Get the corner points of an element | [Extract coordinates from IFC (python)](https://stackoverflow.com/questions/37897234/extract-coordinates-from-ifc-python) |
| [070](cases/070_walls_without_openings.py) | Get walls as if they had no openings | [Extracting IfcWall verts but without openings](https://www.github.com/IfcOpenShell/IfcOpenShell/discussions/4460) |
| [071](cases/071_openings_at_the_edge.py) | Cut a door that touches the end of the wall | [IFC geometry issue: walls with openings](https://forums.autodesk.com/t5/revit-architecture-forum/ifc-geometry-issue-walls-with-openings/td-p/11701819) |
| [072](cases/072_bent_pipe.py) | Draw a bent pipe as an arc, not as a full ring | [IfcSweptDiskSolid is not displayed correctly in any of the viewers](https://forums.buildingsmart.org/t/ifcsweptdisksolid-is-not-displayed-correctly-in-any-of-the-viewers-i-tried/2915) |
| [073](cases/073_flipped_faces.py) | Repair a mesh with a face turned inside out | [Inconsistent face winding in faceted body](https://github.com/Autodesk/revit-ifc/issues/1031) |
| [074](cases/074_beam_with_two_shapes.py) | Show all the parts of an element with two shapes | [Missing entity in IfcProductDefinitionShape](https://society.solibri.com/topic/2049/missing-entity-in-ifcproductdefinitionshape) |
| [075](cases/075_colours.py) | Keep the colour, wherever the exporter put it | [Where and how will my colors be saved in IFC?](https://forums.buildingsmart.org/t/where-and-how-will-my-colors-be-saved-in-ifc/1806) |
| [076](cases/076_lines_only.py) | Find elements that are only lines | [Imported IFC shows strings and points white](https://forums.autodesk.com/t5/navisworks-forum/imported-ifc-shows-strings-and-points-white/m-p/13733076) |
| [077](cases/077_product_library.py) | Open a product library of a manufacturer | [BIMobject IFC files always show No Geometry](https://community.osarch.org/discussion/3428/bimobject-ifc-files-in-project-library-always-show-no-geometry-geometry-is-on-instance-not-on-t) |
| [078](cases/078_far_from_origin.py) | Convert a model that is hundreds of kilometres from the origin | [IFC import bug (mesh corrupted far from origin)](https://discourse.mcneel.com/t/ifc-import-bug/176907) |
| [079](cases/079_map_coordinates.py) | Compute the map coordinates of a point | [IfcExport IfcProjectedCRS IfcMapConversion](https://forums.autodesk.com/t5/revit-architecture-forum/ifcexport-ifcprojectedcrs-ifcmapconversion/td-p/12560178) |
| [080](cases/080_heavy_elements.py) | Find what makes a model heavy | [IFC export issue: model size](https://forum.vectorworks.net/topic/133063-ifc-export-issue-model-size/) |

### Clashes and versions

| Case | What it does | Asked in |
|---|---|---|
| [081](cases/081_ducts_through_walls.py) | Find ducts that run through walls and slabs | [Clash detection for IFC file](https://forums.autodesk.com/t5/navisworks-forum/clash-detection-for-ifc-file/td-p/5064656) |
| [082](cases/082_room_for_insulation.py) | Find pipes that are too close to a wall | [BlenderBIM: clash detection first impressions](https://community.osarch.org/discussion/1000) |
| [083](cases/083_modelled_twice.py) | Find elements that are modelled twice | [Tekla IFC in Revit: duplicate elements](https://forums.autodesk.com/t5/revit-structure-forum/tekla-ifc-revit-duplicate-elements/m-p/11361915) |
| [084](cases/084_clash_list.py) | Send clashes as a table with storeys | [Clash detection: general object vs MEP](https://connect.allplan.com/forum/topics/topic/topics/bimplus-user-forum/clash-detection-general-object-vs-mep.html) |
| [085](cases/085_clash_with_two_origins.py) | Clash two models that have different origins | [IFC models appear aligned in Navisworks but not in Trimble Connect](https://community.trimble.com/question/ifc-models-appear-aligned-in-navisworks-but-not-tc) |
| [086](cases/086_what_changed.py) | Compare two issues of a model | [Is there any command line tool to diff two IFC models?](https://forums.buildingsmart.org/t/is-there-any-command-line-tool-to-diff-two-ifc-models/1252) |
| [087](cases/087_which_shapes_changed.py) | Find elements whose shape or place changed | [Using the xBIM Essentials to read and highlight the difference between two IFC files](https://github.com/xBimTeam/XbimEssentials/issues/513) |
| [088](cases/088_holes_for_ducts.py) | List the holes the builder has to leave open | [Clash detection for IFC file](https://forums.autodesk.com/t5/navisworks-forum/clash-detection-for-ifc-file/td-p/5064656) |

### Change and create files

| Case | What it does | Asked in |
|---|---|---|
| [089](cases/089_add_a_property.py) | Add a property to elements | [How to add a new property and value to an object?](https://community.osarch.org/discussion/711) |
| [090](cases/090_update_from_a_table.py) | Update properties from a table | [How can I update specific property set values in IFC?](https://community.safe.com/transformers-9/how-can-i-update-change-specific-propertyset-values-ifc-26409) |
| [091](cases/091_rename_a_storey.py) | Rename a storey | [Issue with renaming My Storey](https://community.osarch.org/discussion/comment/18618) |
| [092](cases/092_remove_rooms.py) | Remove rooms before sending a model | [Remove IfcSpaces with IfcOpenShell](https://community.osarch.org/discussion/265) |
| [093](cases/093_new_guid.py) | Give a copied element its own GlobalId | [Guarantee unique IFC GUID after IFC export](https://forums.autodesk.com/t5/revit-ideas/guarantee-unique-ifc-guid-after-ifc-export/idi-p/8303730) |
| [094](cases/094_one_storey_as_ifc.py) | Cut one storey out of a model | [Safely split an IFC](https://community.osarch.org/discussion/106) |
| [095](cases/095_small_changes_only.py) | Change one value and nothing else | [Bonsai/IfcOpenShell rewrites all float values](https://github.com/IfcOpenShell/IfcOpenShell/issues/7696) |
| [096](cases/096_wall_with_window.py) | Write a wall with a window from code | [Adding a wall with an opening (xBIM)](https://stackoverflow.com/questions/70613647/adding-a-wall-with-an-opening-xbim) |
| [097](cases/097_mesh_to_ifc.py) | Turn a mesh into an IFC element | [Converting 3D files (PLY / STL / glTF) to IFC?](https://github.com/IfcOpenShell/IfcOpenShell/discussions/4503) |
| [098](cases/098_same_guids_every_time.py) | Keep the GlobalIds when a model is exported again | [Change GUID of element?](https://community.osarch.org/discussion/comment/13304) |
| [099](cases/099_merge_two_files.py) | Merge two models into one file | [IFC import and merge](https://community.osarch.org/discussion/447) |
| [100](cases/100_georeference_a_model.py) | Give a model its place on the map | [Geolocation Management of IFC Files in Bonsai](https://community.osarch.org/discussion/2999) |

### Quantity takeoff

| Case | What it does | Asked in |
|---|---|---|
| [101](cases/101_where_is_the_volume.py) | Find in which quantity set each class keeps its volume | [Volume stored](https://forums.buildingsmart.org/t/volume-stored/2547) |
| [102](cases/102_gross_and_net_walls.py) | Get gross and net wall areas side by side | [Wall gross areas and volumes](https://forums.autodesk.com/t5/revit-architecture-forum/wall-gross-areas-and-volumes/td-p/8625262) |
| [103](cases/103_formwork_of_columns.py) | Compute the formwork area of columns | [Calculating contact surface area for formwork scheduling](https://forums.autodesk.com/t5/revit-structure-forum/calculating-contact-surface-area-for-formwork-scheduling/m-p/11835115) |
| [104](cases/104_beam_width_and_height.py) | Get the width and height of beams | [Width and height of IfcBeam](https://forums.buildingsmart.org/t/width-and-height-of-ifcbeam/4213) |
| [105](cases/105_ducts_without_sizes.py) | Take off ducts whose width and height are empty | [IFC quantities](https://forums.autodesk.com/t5/revit-mep-forum/ifc-quantities/td-p/7105402) |
| [106](cases/106_write_missing_volumes.py) | Write the volumes a file does not have into the file | [Having trouble getting quantification information from .IFC file](https://forums.autodesk.com/t5/navisworks-forum/having-trouble-getting-quantification-information-from-ifc-file/td-p/6230329) |
| [107](cases/107_openings_taken_out.py) | Check that the openings are taken out of the volumes | [IFC to RVT to IFC: correct volumes](https://forums.autodesk.com/t5/revit-architecture-forum/ifc-to-rvt-to-ifc-correct-volumes-revit/m-p/13888299) |

### Units

| Case | What it does | Asked in |
|---|---|---|
| [108](cases/108_doors_in_metres.py) | Compare doors in metres with walls in millimetres | [Units for quantities](https://community.osarch.org/discussion/comment/23117/) |
| [109](cases/109_volume_in_cubic_feet.py) | Add up volumes when some are in cubic feet | [IFC exporting volume as cubic feet](https://forums.autodesk.com/t5/revit-structure-forum/ifc-exporting-volume-as-cubic-feet/td-p/12979496) |
| [110](cases/110_model_in_feet.py) | Read a model that is in feet as metric quantities | [Export to IFC: imperial units?](https://forums.autodesk.com/t5/revit-architecture-forum/export-to-ifc-imperial-units/td-p/6466031) |
| [111](cases/111_models_with_other_units.py) | Add up two models that have different units | [IFC import: handling of length units](https://forum.bricsys.com/discussion/34175/ifc-import-handling-of-length-units) |
| [112](cases/112_wrong_scale.py) | Notice a model that is a thousand times too large | [Ifc export wrong scale](https://forums.sketchup.com/t/ifc-export-wrong-scale/212339) |
| [113](cases/113_change_a_value_with_a_unit.py) | Change a quantity that has a unit of its own | [Units for quantities](https://community.osarch.org/discussion/comment/23117/) |

### Materials

| Case | What it does | Asked in |
|---|---|---|
| [114](cases/114_list_all_materials.py) | List all materials of a model | [IFC materials](https://forums.buildingsmart.org/t/ifc-materials/4861) |
| [115](cases/115_materials_to_a_spreadsheet.py) | Put the materials of every element in a spreadsheet | [BBIM spreadsheet import and export: material extraction](https://community.osarch.org/discussion/comment/18071/) |
| [116](cases/116_each_layer_on_its_own.py) | Count each layer of a wall with its own volume | [Material takeoff counts all layers](https://forums.autodesk.com/t5/revit-architecture-forum/material-takeoff-counts-all-layers/m-p/5478598) |
| [117](cases/117_frame_and_glass.py) | Tell the frame of a window from its glass | [IfcMaterialConstituent and IfcMaterial](https://community.graphisoft.com/t5/Collaboration-with-other/IfcMaterialConstituent-gt-IfcMaterial-Material-Attribute-lt-AC/td-p/333835) |
| [118](cases/118_weight_from_density.py) | Get weights from the density of the materials | [Materials properties of IFC](https://community.safe.com/transformers-9/materials-properties-of-ifc-8940) |
| [119](cases/119_elements_without_material.py) | Find elements that have no material | [IFC misses material information](https://speckle.community/t/ifc-misses-material-information/20066) |
| [120](cases/120_assign_materials.py) | Give the elements of an imported file their materials | [Assigning materials to imported IFC files](https://forums.autodesk.com/t5/revit-architecture-forum/assigning-materials-to-imported-ifc-files/td-p/8710320) |
| [121](cases/121_change_a_material.py) | Change the material of one element | [Linked IFC: change material](https://forums.autodesk.com/t5/revit-architecture-forum/linked-ifc-change-material/td-p/13345484) |
| [122](cases/122_layers_against_width.py) | Check that the layers of a wall add up to its width | [Export wall layers information to IFC](https://forums.autodesk.com/t5/revit-architecture-forum/export-wall-layers-information-to-ifc/td-p/13678747) |

<!-- end of cases -->

## What ifcnext cannot do yet

These cases print a line that starts with `LIMIT` and answer the question in another way, or show what goes wrong. When a limit is gone,
its case fails with `FIXED`, so that it gets updated.

<!-- limits -->

| Case | Limit |
|---|---|
| [004](cases/004_who_made_it.py) | The Python SDK does not give the file header (author, time, description). The command `ifcnext info` does. |
| [017](cases/017_loose_elements.py) | `tree()` leaves such elements out without a warning, and a plain `validate` does not name them. |
| [018](cases/018_fire_zones.py) | Zones joined by IfcRelReferencedInSpatialStructure are not in `tree()` and have no storey. |
| [057](cases/057_type_of_another_class.py) | `validate` against the schema does not report such pairs. The case compares the names. |
| [058](cases/058_quantities_against_shape.py) | There is no ready made check that compares quantities with the geometry. The case does it in ten lines. |
| [064](cases/064_has_a_map_position.py) | `info` does not tell the map position. It has to be read from the raw entities. |
| [076](cases/076_lines_only.py) | Elements made only of curves are left out of the 3D formats, and the report does not say so. |
| [077](cases/077_product_library.py) | The shape of a type without an occurrence is not converted, and the empty result has no warning. |
| [078](cases/078_far_from_origin.py) | OBJ is a text format, but its coordinates are rounded to 32 bits as well. |
| [079](cases/079_map_coordinates.py) | No option applies the map conversion. The case does the calculation itself. |
| [080](cases/080_heavy_elements.py) | No command lists triangles per element or per class. The case counts them. |
| [082](cases/082_room_for_insulation.py) | A key that ifcnext does not know, such as a misspelt option, is ignored without a message. |
| [085](cases/085_clash_with_two_origins.py) | `clash` compares model coordinates and does not say that the map conversions differ. |
| [094](cases/094_one_storey_as_ifc.py) | The shapes of deleted elements stay in the file, so it does not get as small as it could. |
| [096](cases/096_wall_with_window.py) | With `extend_start` or `extend_end` the quantities of the wall leave out the extra length. |
| [098](cases/098_same_guids_every_time.py) | A `seed` given as a number has no effect, and nothing says so. Give it as text. |
| [099](cases/099_merge_two_files.py) | There is no merge. The models can be read, clashed and exported side by side. |
| [100](cases/100_georeference_a_model.py) | Neither the writer nor the editor has an operation for the map conversion. The case adds the two lines as text. |

<!-- end of limits -->

## Models

| Folder | Content | Licence |
|---|---|---|
| `models/` | A small office on three storeys with its pipes, steel, rebar and a schedule, a workshop with every kind of material, a cabin in feet and a file with mixed units, written by `make_models.py`. All sizes are in that script | As this repository |
| `models/questions/` | One small file for each special problem of a question, written for this folder. No file of a user is copied | As this repository |
| `models/buildingsmart/` | Real models of buildingSMART International from [Sample-Test-Files](https://github.com/buildingSMART/Sample-Test-Files), commit `5030f652e85d3e679b392fcb38bfa3328d6d9f79`. The content is unchanged, `Infra-Bridge.ifc` is packed with gzip | [CC BY 4.0](models/buildingsmart/LICENSE) |

The prices and carbon factors in the cases are examples, not real data.

## Add a case

Copy a case, give it the next number and keep the first lines (`Need`, `From` and, if there is one, `Limit`). Work out the expected answer by hand
or with another program, not with ifcnext. Then run `python run_all.py --readme` to update the tables above.
