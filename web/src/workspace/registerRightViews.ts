import FilesArea from '../components/files/FilesArea.vue'
import { texts } from '../texts'
import { addRightView } from './rightView'

addRightView({
  id: 'files',
  icon: 'files',
  label: texts.files,
  count: () => 0,
  countLabel: () => '',
  shown: () => true,
  component: FilesArea,
})
